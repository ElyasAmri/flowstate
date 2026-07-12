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

export function setLang(next: Lang): void {
  lang.current = next;
  document.documentElement.lang = next;
  document.documentElement.dir = next === "ar" ? "rtl" : "ltr";
}
