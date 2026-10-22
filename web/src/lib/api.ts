// Thin client over the runtime service API (server/src/api.rs).

export interface DoorField {
  name: string;
  type: string;
  required: boolean;
  description?: string | null;
  default?: string | null;
}

export interface Door {
  flowId: string;
  flowTitle: string;
  doorId: string;
  doorLabel: string;
  description?: string | null;
  fields: DoorField[];
}

export interface TaskView {
  id: string;
  runId: string;
  caseReference: string;
  nodeId: string;
  label: string;
  prompt: string;
  status: string;
  assignee?: string | null;
  createdAt: string;
}

export interface CaseView {
  referenceNo: string;
  flowId: string;
  status: string;
  runStatus: string;
  outcome?: string | null;
  result: string;
  error?: string | null;
  pendingTask?: TaskView | null;
  runId: string;
}

export interface AuditEvent {
  seq: number;
  kind: string;
  nodeId?: string | null;
  detail: Record<string, unknown>;
  hash: string;
  prevHash: string;
  createdAt: string;
}

export interface AuditView {
  runId: string;
  chainValid: boolean;
  events: AuditEvent[];
}

export class ApiError extends Error {
  constructor(
    public status: number,
    message: string,
    public fieldErrors: Record<string, string> = {},
  ) {
    super(message);
  }
}

async function request<T>(
  path: string,
  init: RequestInit = {},
  token?: string,
): Promise<T> {
  const headers = new Headers(init.headers);
  if (init.body && !headers.has("content-type")) headers.set("content-type", "application/json");
  if (token) headers.set("authorization", `Bearer ${token}`);
  const resp = await fetch(path, { ...init, headers });
  const text = await resp.text();
  const body = text ? JSON.parse(text) : null;
  if (!resp.ok) {
    throw new ApiError(resp.status, body?.error ?? `HTTP ${resp.status}`, body?.fieldErrors ?? {});
  }
  return body as T;
}

// --- citizen (public) ---------------------------------------------------------

export const listDoors = () => request<Door[]>("/api/doors");

export interface DocumentView {
  id: string;
  filename: string;
  mime: string;
  size: number;
  createdAt: string;
}

/** Upload a citizen document; returns its id for the submit attachments. */
export async function uploadFile(file: File): Promise<DocumentView> {
  const resp = await fetch(
    `/api/uploads?filename=${encodeURIComponent(file.name)}`,
    { method: "POST", headers: { "content-type": file.type }, body: file },
  );
  const body = await resp.json();
  if (!resp.ok) throw new ApiError(resp.status, body?.error ?? `HTTP ${resp.status}`);
  return body as DocumentView;
}

export function intakePayload(
  fields: DoorField[],
  values: Record<string, string>,
  uploads: Record<string, string>,
): Record<string, string | number | boolean> {
  const payload: Record<string, string | number | boolean> = {};
  for (const field of fields) {
    const raw = field.type === "file" ? uploads[field.name] ?? "" : values[field.name] ?? "";
    if (!raw.trim() && !field.required) continue;
    if (field.type === "boolean" && (raw === "true" || raw === "false")) {
      payload[field.name] = raw === "true";
    } else if (field.type === "number" && raw.trim()) {
      const number = Number(raw);
      if (!Number.isFinite(number)) {
        throw new ApiError(400, "invalid submission", { [field.name]: "expected_number" });
      }
      payload[field.name] = number;
    } else {
      payload[field.name] = raw;
    }
  }
  return payload;
}

export interface SubmissionAttempt {
  key: string;
  flowId: string;
  doorId: string;
  payload: Record<string, string | number | boolean>;
  contact?: string;
  attachments: string[];
}

export function prepareSubmission(
  flowId: string,
  doorId: string,
  payload: Record<string, string | number | boolean>,
  contact?: string,
  attachments: string[] = [],
): SubmissionAttempt {
  return { key: crypto.randomUUID(), flowId, doorId, payload: { ...payload }, contact, attachments: [...attachments] };
}

export const submit = (attempt: SubmissionAttempt) =>
  request<CaseView>(
    `/api/flows/${encodeURIComponent(attempt.flowId)}/doors/${encodeURIComponent(attempt.doorId)}/submit`,
    {
      method: "POST",
      headers: { "Idempotency-Key": attempt.key },
      body: JSON.stringify({ payload: attempt.payload, contact: attempt.contact || null, attachments: attempt.attachments }),
    },
  );

export const caseByReference = (reference: string) =>
  request<CaseView>(`/api/cases/${encodeURIComponent(reference.trim())}`);

// --- staff (session or machine token) ---------------------------------------------

export interface UserView {
  id: string;
  username: string;
  displayName: string;
  role: string;
}

export interface MeView {
  machine: boolean;
  user?: UserView;
}

export const login = (username: string, password: string) =>
  request<{ token: string; user: UserView }>("/api/auth/login", {
    method: "POST",
    body: JSON.stringify({ username, password }),
  });

export const logout = (token: string) =>
  request<null>("/api/auth/logout", { method: "POST", body: "{}" }, token);

export const me = (token: string) => request<MeView>("/api/auth/me", {}, token);

export interface RecoveryCase {
  runId: string;
  caseReference: string;
  flowId: string;
  caseStatus: string;
  runStatus: string;
  failureReason: string;
  diagnostic: string | null;
  eventCount: number;
  updatedAt: string;
  intakeStatus: string | null;
  lastNodeId: string | null;
  retrySafe: boolean;
}

export interface RecoveryDetail {
  case: RecoveryCase;
  audit: AuditView;
  documents: DocumentView[];
}

export type RecoveryAction = "retry" | "record_review" | "close_external" | "cancel";
export interface RecoveryDecision {
  action: RecoveryAction;
  expectedEventCount: number;
  note: string;
  evidence?: string;
}

export const listRecovery = (offset: number, token: string) =>
  request<RecoveryCase[]>(`/api/recovery?offset=${offset}&limit=50`, {}, token);

export const recoveryDetail = (runId: string, token: string) =>
  request<RecoveryDetail>(`/api/recovery/${encodeURIComponent(runId)}`, {}, token);

export const decideRecovery = (runId: string, decision: RecoveryDecision, token: string) =>
  request<CaseView>(`/api/recovery/${encodeURIComponent(runId)}`, {
    method: "POST", body: JSON.stringify(decision),
  }, token);

export const listTasks = (status: string, token: string) =>
  request<TaskView[]>(`/api/tasks?status=${status}`, {}, token);

/** Claims are attributed server-side to the logged-in identity. */
export const claimTask = (id: string, token: string) =>
  request<TaskView>(
    `/api/tasks/${encodeURIComponent(id)}/claim`,
    { method: "POST", body: "{}" },
    token,
  );

export const resolveTask = (
  id: string,
  decision: "approve" | "reject",
  note: string,
  token: string,
) =>
  request<CaseView>(
    `/api/tasks/${encodeURIComponent(id)}/resolve`,
    {
      method: "POST",
      body: JSON.stringify({ decision, note: note || null }),
    },
    token,
  );

export const runAudit = (runId: string, token: string) =>
  request<AuditView>(`/api/runs/${encodeURIComponent(runId)}/audit`, {}, token);

export const caseDocuments = (reference: string, token: string) =>
  request<DocumentView[]>(
    `/api/cases/${encodeURIComponent(reference)}/documents`,
    {},
    token,
  );

/** URL serving a document's bytes; the token rides as a query parameter
 *  because <img>/<a> cannot send headers. */
export const documentUrl = (id: string, token: string) =>
  `/api/documents/${encodeURIComponent(id)}?access_token=${encodeURIComponent(token)}`;
