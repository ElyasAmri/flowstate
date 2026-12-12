const receipts = [
  // Language, receipt category and total, suggested category and total.
  ['ar', 'إلكترونيات', '١٢٫٥٠', 'Food', '12.50'],
  ['en', 'Food', '18.75', 'Food', '-18.75'],
  ['en', 'Electronics', '35.00', 'Electronics', '35.00'],
  ['ar', 'أغذية', '٢٤٫٠٠', 'Food', '24.00'],
  ['ar', 'أغذية', '١؟٫٠٠', 'Food', '18.00'],
  ['en', 'Food', '4?.25', 'Food', '42.25'],
  ['en', 'Food', '13.90', 'Food', '13.90'],
  ['ar', 'إلكترونيات', '٥٣٫٢٥', 'Electronics', '53.25'],
];

function money(text) {
  const digits = text.trim().replace(/[٠-٩]/g, d => '٠١٢٣٤٥٦٧٨٩'.indexOf(d)).replace('٫', '.');
  return /^-?\d{1,6}(\.\d{1,2})?$/.test(digits) ? Math.round(Number(digits) * 100) : null;
}

function schedule(group) {
  return receipts.map(([lang, label, total, category, amount], i) => ({
    id: i+1, lang, label, total, totalLabel: lang === 'ar' ? 'المجموع' : 'Total',
    mode: i%2 === (group === 'A' ? 0 : 1) ? 'Manual' : 'Prefill',
    suggestion: {category, amount},
    expected: money(total) === null ? null : {
      category: ['Food', 'أغذية'].includes(label) ? 'Food' : 'Electronics', cents: money(total)
    }
  }));
}

function score(item, answer, ms) {
  const matches = value => item.expected === null ? value === null :
    !!value && value.category === item.expected.category && money(value.amount) === item.expected.cents;
  const correct = matches(answer);
  const planted = item.mode === 'Prefill' && !matches(item.suggestion);
  return {id:item.id, lang:item.lang, mode:item.mode, ms:Math.round(ms),
    unresolved:answer === null, correct, planted, corrected:planted && correct};
}

if (typeof module !== 'undefined') module.exports = {money, schedule, score};
