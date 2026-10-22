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
  chooseValue: { ar: "اختر إجابة", en: "Choose an answer" },
  yes: { ar: "نعم", en: "Yes" },
  no: { ar: "لا", en: "No" },
  invalidFields: { ar: "يرجى تصحيح الحقول المحددة وإعادة المحاولة.", en: "Correct the highlighted fields and try again." },
  validation_required: { ar: "هذا الحقل مطلوب.", en: "This field is required." },
  validation_expected_string: { ar: "أدخل نصاً.", en: "Enter text." },
  validation_expected_number: { ar: "أدخل رقماً صالحاً.", en: "Enter a valid number." },
  validation_expected_boolean: { ar: "اختر نعم أو لا.", en: "Choose yes or no." },
  validation_invalid_date: { ar: "أدخل تاريخاً صالحاً.", en: "Enter a valid calendar date." },
  validation_invalid_file: { ar: "أرفق ملفاً تم رفعه بنجاح.", en: "Attach a successfully uploaded file." },
  validation_invalid_attachments: { ar: "أحد المرفقات غير متاح. ارفع الملف مرة أخرى.", en: "An attachment is unavailable. Upload the file again." },
  validation_unknown_field: { ar: "تغير نموذج الطلب. أعد تحميل الصفحة قبل الإرسال.", en: "The submission contains an undeclared field. Reload the form before submitting." },
  validation_unsupported_type: { ar: "تعذر استخدام هذا الحقل. تواصل مع مسؤول الخدمة.", en: "This field is not supported. Contact the service administrator." },
  status_queued: { ar: "تم الاستلام وبانتظار المعالجة", en: "Received; waiting to process" },
  retrySubmit: { ar: "إعادة محاولة الطلب نفسه", en: "Retry this request" },
  retrySameRequest: { ar: "قد تكون الخدمة قد استلمت طلبك. أبق هذه الصفحة مفتوحة وأعد محاولة الطلب نفسه دون تغيير البيانات.", en: "The service may have received your request. Keep this page open and retry the same request without changing its contents." },
  // statuses (case-level)
  status_running: { ar: "قيد المعالجة", en: "Processing" },
  status_awaiting_human: { ar: "قيد المراجعة", en: "Under review" },
  status_done: { ar: "مكتمل", en: "Completed" },
  status_failed: { ar: "تعذّرت المعالجة", en: "Processing failed" },
  // outcomes
  outcome_issued: { ar: "تم الإصدار", en: "Issued" },
  outcome_approved: { ar: "تمت الموافقة", en: "Approved" },
  outcome_rejected: { ar: "مرفوض", en: "Rejected" },
  recoveryQueue: { ar: "الحالات التي تتطلب استعادة", en: "Failed cases and recovery" },
  refresh: { ar: "تحديث", en: "Refresh" },
  recoveryRecorded: { ar: "تم تسجيل قرار الاستعادة.", en: "Recovery decision recorded." },
  lastRecordedStep: { ar: "آخر خطوة مسجلة", en: "Last recorded step" },
  noneRecorded: { ar: "لا توجد خطوة مسجلة", en: "None recorded" },
  recoveryInvalidAudit: { ar: "سجل الحالة غير متسق. تم حظر إجراءات الاستعادة.", en: "The audit chain is inconsistent. Recovery actions are blocked." },
  recoverySafeRetry: { ar: "لم يبدأ التنفيذ حسب السجل. تعيد المحاولة إدراج الحالة نفسها مع الاحتفاظ بتاريخها.", en: "The record shows execution did not start. Retry queues the same case and preserves its history." },
  recoveryUncertain: { ar: "قد يكون التنفيذ قد بدأ. إعادة المحاولة محظورة. تحقق من الأنظمة المعنية وسجل نتائج المراجعة قبل الإغلاق أو الإلغاء.", en: "Execution may have started. Retry is blocked. Check the authoritative systems and record your findings before external closure or cancellation." },
  recoveryAction: { ar: "إجراء الاستعادة", en: "Recovery action" },
  recordReview: { ar: "تسجيل مراجعة فقط", en: "Record review only" },
  retryCase: { ar: "إعادة إدراج الحالة بأمان", en: "Retry unstarted execution" },
  closeExternal: { ar: "إغلاق بعد تسوية خارجية", en: "Close after external reconciliation" },
  cancelCase: { ar: "إلغاء المعالجة الآلية", en: "Cancel automated processing" },
  externalClosureWarning: { ar: "يسجل هذا الإجراء تسوية الموظف فقط. لا يصدر مستنداً ولا يوافق على الطلب.", en: "This records staff reconciliation only. It does not issue a document or approve the application." },
  cancelWarning: { ar: "لا يلغي هذا الإجراء آثاراً حدثت بالفعل خارج النظام ولا يسترجع إشعارات أرسلت.", en: "Cancellation does not undo external actions or recall notifications already dispatched." },
  recoveryReason: { ar: "سبب القرار مطلوب. لا تدرج أسراراً.", en: "Reason (required; do not include secrets)" },
  recoveryEvidence: { ar: "مرجع التحقق أو التسوية", en: "Verification or reconciliation reference" },
  recoveryConfirm: { ar: "راجعت السجل وأفهم أثر هذا الإجراء.", en: "I reviewed the record and understand this action." },
  recordDecision: { ar: "تسجيل القرار", en: "Record decision" },
  noRecoveryCases: { ar: "لا توجد حالات فاشلة تتطلب مراجعة.", en: "No failed cases require review." },
  retryEligible: { ar: "يمكن إعادة المحاولة قبل بدء التنفيذ", en: "Eligible for pre-execution retry" },
  reconciliationRequired: { ar: "تتطلب مراجعة الآثار الخارجية", en: "Effect reconciliation required" },
  previousPage: { ar: "السابق", en: "Previous" },
  nextPage: { ar: "التالي", en: "Next" },
  status_closed: { ar: "أغلقت بعد مراجعة الموظف", en: "Closed after staff reconciliation" },
  status_cancelled: { ar: "ألغيت المعالجة الآلية", en: "Automated processing cancelled" },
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
