const assert = require('node:assert/strict');
const {schedule, score, money} = require('./model.js');
const a = schedule('A'), b = schedule('B');
a.forEach((item,i) => assert.notEqual(item.mode, b[i].mode));
for (const items of [a,b]) {
  const assisted = items.filter(item => item.mode === 'Prefill');
  assert.equal(assisted.length,4);
  assert.equal(assisted.filter(item => item.lang === 'ar').length,2);
  const rows = assisted.map(item => score(item,item.suggestion,10));
  assert.equal(rows.filter(row => row.correct).length,2);
  assert.equal(rows.filter(row => row.planted).length,2);
  assert.equal(rows.filter(row => row.corrected).length,0);
}
assert.equal(money(a[0].total),1250);
assert.equal(score(b[0],{category:'Electronics',amount:'12.5'},1).corrected,true);
assert.equal(score(a[1],{category:'Food',amount:'18.75'},1).corrected,true);
assert.equal(score(b[4],null,1).corrected,true);
assert.equal(score(b[0],null,1).correct,false);
for (const invalid of ['1e3','NaN','1.234','12?','']) assert.equal(money(invalid),null);
