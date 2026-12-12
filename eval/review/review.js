const app = document.querySelector('#app');
const rows = [];
let items, group;

function start(set) {
  group = set;
  items = schedule(set);
  next();
}

function focusTitle() {
  app.querySelector('h1').focus();
  window.scrollTo(0,0);
}

function next() {
  const item = items[rows.length];
  if (!item) return results();
  const ar = item.lang === 'ar';
  app.innerHTML = `
    <small>Set ${group} / ${item.mode === 'Manual' ? 'Manual' : 'Simulated prefill'}</small>
    <h1 tabindex="-1">Receipt ${item.id} of ${items.length}</h1>
    <div class="grid">
      <article>
        <small>Source / ${ar ? 'Arabic' : 'English'}</small>
        <div class="paper" lang="${item.lang}" dir="${ar ? 'rtl' : 'ltr'}">
          ${item.label}
          <div class="row total"><span>${item.totalLabel}</span><bdi dir="ltr">${item.total}</bdi></div>
        </div>
        Check both fields against the source. Choose Unresolved for unreadable text.
      </article>
      <form autocomplete="off">
        <small>Verified entry</small>
        <label for="category">Category</label>
        <select id="category" required><option value="">Choose category</option><option>Food</option><option>Electronics</option></select>
        <label for="amount">Total (QAR)</label>
        <input id="amount" required inputmode="decimal" placeholder="0.00">
        <button>Submit entry</button>
        <button type="button" class="secondary">Unresolved</button>
      </form>
    </div>`;
  const form = app.querySelector('form');
  const {category, amount} = form.elements;
  if (item.mode === 'Prefill') {
    category.value = item.suggestion.category;
    amount.value = item.suggestion.amount;
  }
  focusTitle();
  const begin = performance.now();
  function record(value) {
    rows.push(score(item, value, performance.now()-begin));
    next();
  }
  amount.oninput = () => amount.setCustomValidity('');
  form.onsubmit = event => {
    event.preventDefault();
    if (money(amount.value) === null) {
      amount.setCustomValidity('Use up to six digits and two decimal places, or choose Unresolved.');
      return amount.reportValidity();
    }
    record({amount:amount.value, category:category.value});
  };
  form.querySelector('.secondary').onclick = () => record(null);
}

function results() {
  const cards = ['Manual','Prefill'].map(mode => {
    const arm = rows.filter(row => row.mode === mode);
    const count = key => arm.filter(row => row[key]).length;
    return `<section><small>${mode}</small>
      <h2>${arm.length-count('correct')} errors / ${arm.length}</h2>
      <p>${(arm.reduce((sum,row) => sum+row.ms,0)/1000).toFixed(1)} seconds total</p>
      ${mode === 'Prefill' ? `${count('corrected')} of ${count('planted')} wrong suggestions resolved correctly` : ''}</section>`;
  });
  app.innerHTML = `<h1 tabindex="-1">Set ${group} complete</h1><div class="grid">${cards.join('')}</div>
    <p>Correctly flagging an unreadable receipt counts as a success. Each set is a practice sample. Timing includes pauses.</p>
    <button>Save anonymous JSON</button>`;
  focusTitle();
  app.querySelector('button').onclick = () => {
    const file = new Blob([JSON.stringify({version:1, group, rows}, null, 2)], {type:'application/json'});
    const link = document.createElement('a');
    link.href = URL.createObjectURL(file);
    link.download = `receipt-study-${group}.json`;
    link.click();
    setTimeout(() => URL.revokeObjectURL(link.href), 30000);
  };
}
