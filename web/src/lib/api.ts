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
  ) {
    super(message);
  }
}

async function request<T>(
  path: string,
  init: RequestInit = {},
  token?: string,
): Promise<T> {
  const headers: Record<string, string> = {
    ...(init.body ? { "content-type": "application/json" } : {}),
    ...(token ? { authorization: `Bearer ${token}` } : {}),
  };
  const resp = await fetch(path, { ...init, headers });
  const text = await resp.text();
  const body = text ? JSON.parse(text) : null;
  if (!resp.ok) {
    throw new ApiError(resp.status, body?.error ?? `HTTP ${resp.status}`);
  }
  return body as T;
}

// --- citizen (public) ---------------------------------------------------------

export const listDoors = () => request<Door[]>("/api/doors");

export const submit = (
  flowId: string,
  doorId: string,
  payload: Record<string, string | number | boolean>,
  contact?: string,
) =>
  request<CaseView>(
    `/api/flows/${encodeURIComponent(flowId)}/doors/${encodeURIComponent(doorId)}/submit`,
    { method: "POST", body: JSON.stringify({ payload, contact: contact || null }) },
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
