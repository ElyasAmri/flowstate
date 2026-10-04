// Minimal bilingual dictionary (Arabic-first) shared by both surfaces.
// Switching the language flips document direction; all layout uses logical
// CSS properties so RTL/LTR both render correctly.

export type Lang = "ar" | "en";

const dict = {
  // shared
  appTitle: { ar: "الخدمات الحكومية", en: "Government Services" },
  loading: { ar: "جارٍ التحميل…", en: "Loading…" },
  error: { ar: "حدث خطأ", en: "Something went wrong" },
  // citizen
  submitTab: { ar: "تقديم طلب", en: "Submit an application" },
  trackTab: { ar: "متابعة طلب", en: "Track an application" },
  service: { ar: "الخدمة", en: "Service" },
  submitBtn: { ar: "إرسال الطلب", en: "Submit" },
  submitting: { ar: "جارٍ الإرسال…", en: "Submitting…" },
  submittedTitle: { ar: "تم استلام طلبك", en: "Your application was received" },
  keepReference: {
    ar: "احتفظ برقم الطلب لمتابعة حالته:",
    en: "Keep this reference number to track your application:",
  },
  trackAnother: { ar: "متابعة الطلب", en: "Track this application" },
  newApplication: { ar: "طلب جديد", en: "New application" },
  referenceLabel: { ar: "رقم الطلب", en: "Reference number" },
  trackBtn: { ar: "استعلام", en: "Look up" },
  statusLabel: { ar: "حالة الطلب", en: "Application status" },
  outcomeLabel: { ar: "النتيجة", en: "Outcome" },
  messageLabel: { ar: "الرسالة", en: "Message" },
  noDoors: {
    ar: "لا توجد خدمات متاحة حالياً.",
    en: "No services are available right now.",
  },
  contactLabel: {
    ar: "بريد إلكتروني أو هاتف لتنبيهك عند صدور القرار (اختياري)",
    en: "Email or phone to notify you of the decision (optional)",
  },
  required: { ar: "مطلوب", en: "required" },
  chooseValue: { ar: "\u0627\u062e\u062a\u0631 \u0625\u062c\u0627\u0628\u0629", en: "Choose an answer" },
  yes: { ar: "\u0646\u0639\u0645", en: "Yes" },
  no: { ar: "\u0644\u0627", en: "No" },
  invalidFields: { ar: "\u064a\u0631\u062c\u0649 \u062a\u0635\u062d\u064a\u062d \u0627\u0644\u062d\u0642\u0648\u0644 \u0627\u0644\u0645\u062d\u062f\u062f\u0629 \u0648\u0625\u0639\u0627\u062f\u0629 \u0627\u0644\u0645\u062d\u0627\u0648\u0644\u0629.", en: "Correct the highlighted fields and try again." },
  validation_required: { ar: "\u0647\u0630\u0627 \u0627\u0644\u062d\u0642\u0644 \u0645\u0637\u0644\u0648\u0628.", en: "This field is required." },
  validation_expected_string: { ar: "\u0623\u062f\u062e\u0644 \u0646\u0635\u0627\u064b.", en: "Enter text." },
  validation_expected_number: { ar: "\u0623\u062f\u062e\u0644 \u0631\u0642\u0645\u0627\u064b \u0635\u0627\u0644\u062d\u0627\u064b.", en: "Enter a valid number." },
  validation_expected_boolean: { ar: "\u0627\u062e\u062a\u0631 \u0646\u0639\u0645 \u0623\u0648 \u0644\u0627.", en: "Choose yes or no." },
  validation_invalid_date: { ar: "\u0623\u062f\u062e\u0644 \u062a\u0627\u0631\u064a\u062e\u0627\u064b \u0635\u0627\u0644\u062d\u0627\u064b.", en: "Enter a valid calendar date." },
  validation_invalid_file: { ar: "\u0623\u0631\u0641\u0642 \u0645\u0644\u0641\u0627\u064b \u062a\u0645 \u0631\u0641\u0639\u0647 \u0628\u0646\u062c\u0627\u062d.", en: "Attach a successfully uploaded file." },
  validation_invalid_attachments: { ar: "\u0623\u062d\u062f \u0627\u0644\u0645\u0631\u0641\u0642\u0627\u062a \u063a\u064a\u0631 \u0645\u062a\u0627\u062d. \u0627\u0631\u0641\u0639 \u0627\u0644\u0645\u0644\u0641 \u0645\u0631\u0629 \u0623\u062e\u0631\u0649.", en: "An attachment is unavailable. Upload the file again." },
  validation_unknown_field: { ar: "\u062a\u063a\u064a\u0631 \u0646\u0645\u0648\u0630\u062c \u0627\u0644\u0637\u0644\u0628. \u0623\u0639\u062f \u062a\u062d\u0645\u064a\u0644 \u0627\u0644\u0635\u0641\u062d\u0629 \u0642\u0628\u0644 \u0627\u0644\u0625\u0631\u0633\u0627\u0644.", en: "The submission contains an undeclared field. Reload the form before submitting." },
  validation_unsupported_type: { ar: "\u062a\u0639\u0630\u0631 \u0627\u0633\u062a\u062e\u062f\u0627\u0645 \u0647\u0630\u0627 \u0627\u0644\u062d\u0642\u0644. \u062a\u0648\u0627\u0635\u0644 \u0645\u0639 \u0645\u0633\u0624\u0648\u0644 \u0627\u0644\u062e\u062f\u0645\u0629.", en: "This field is not supported. Contact the service administrator." },
  status_queued: { ar: "\u062a\u0645 \u0627\u0644\u0627\u0633\u062a\u0644\u0627\u0645 \u0648\u0628\u0627\u0646\u062a\u0638\u0627\u0631 \u0627\u0644\u0645\u0639\u0627\u0644\u062c\u0629", en: "Received; waiting to process" },
  retrySubmit: { ar: "\u0625\u0639\u0627\u062f\u0629 \u0645\u062d\u0627\u0648\u0644\u0629 \u0627\u0644\u0637\u0644\u0628 \u0646\u0641\u0633\u0647", en: "Retry this request" },
  retrySameRequest: { ar: "\u0642\u062f \u062a\u0643\u0648\u0646 \u0627\u0644\u062e\u062f\u0645\u0629 \u0642\u062f \u0627\u0633\u062a\u0644\u0645\u062a \u0637\u0644\u0628\u0643. \u0623\u0628\u0642 \u0647\u0630\u0647 \u0627\u0644\u0635\u0641\u062d\u0629 \u0645\u0641\u062a\u0648\u062d\u0629 \u0648\u0623\u0639\u062f \u0645\u062d\u0627\u0648\u0644\u0629 \u0627\u0644\u0637\u0644\u0628 \u0646\u0641\u0633\u0647 \u062f\u0648\u0646 \u062a\u063a\u064a\u064a\u0631 \u0627\u0644\u0628\u064a\u0627\u0646\u0627\u062a.", en: "The service may have received your request. Keep this page open and retry the same request without changing its contents." },
  // statuses (case-level)
  status_running: { ar: "قيد المعالجة", en: "Processing" },
  status_awaiting_human: { ar: "قيد المراجعة", en: "Under review" },
  status_done: { ar: "مكتمل", en: "Completed" },
  status_failed: { ar: "تعذّرت المعالجة", en: "Processing failed" },
  // outcomes
  outcome_issued: { ar: "تم الإصدار", en: "Issued" },
  outcome_approved: { ar: "تمت الموافقة", en: "Approved" },
  outcome_rejected: { ar: "مرفوض", en: "Rejected" },
  // inbox
  inboxTitle: { ar: "صندوق الحالات", en: "Case Inbox" },
  username: { ar: "اسم المستخدم", en: "Username" },
  password: { ar: "كلمة المرور", en: "Password" },
  signIn: { ar: "تسجيل الدخول", en: "Sign in" },
  signOut: { ar: "تسجيل الخروج", en: "Sign out" },
  openTasks: { ar: "حالات بانتظار القرار", en: "Cases awaiting a decision" },
  noTasks: { ar: "لا توجد حالات معلّقة.", en: "No pending cases." },
  claim: { ar: "استلام", en: "Claim" },
  view: { ar: "عرض", en: "Open" },
  approve: { ar: "موافقة", en: "Approve" },
  reject: { ar: "رفض", en: "Reject" },
  decisionNote: { ar: "ملاحظة القرار (اختياري)", en: "Decision note (optional)" },
  caseTrail: { ar: "سجل الحالة", en: "Case trail" },
  agentExchange: { ar: "سؤال وجواب النموذج", en: "Model prompt & reply" },
  submittedPayload: { ar: "بيانات الطلب", en: "Submitted data" },
  documentsTitle: { ar: "المستندات المرفقة", en: "Attached documents" },
  back: { ar: "رجوع", en: "Back" },
  decided: { ar: "تم تسجيل القرار", en: "Decision recorded" },
  claimedBy: { ar: "مستلمة من", en: "Claimed by" },
} as const;

export type Key = keyof typeof dict;

/** Reactive language state; default Arabic for the citizen surface, the
 *  inbox sets its own default. */
export const lang = $state<{ current: Lang }>({ current: "ar" });

export function t(key: Key): string {
  return dict[key][lang.current];
}

export function validationMessage(code: string): string {
  const key = `validation_${code}`;
  return key in dict ? t(key as Key) : t("error");
}

export function setLang(next: Lang): void {
  lang.current = next;
  document.documentElement.lang = next;
  document.documentElement.dir = next === "ar" ? "rtl" : "ltr";
}
