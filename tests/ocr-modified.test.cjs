'use strict';
const test=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const vm=require('node:vm');

const source=fs.readFileSync(path.join(__dirname,'..','ui','ocr.js'),'utf8');

// Run the shipped definitions, not copies of them.
function definition(pattern){
  const match=source.match(pattern);
  assert.ok(match,'definition not found: '+pattern);
  return match[0];
}
const code=[
  definition(/const changed=l=>[^\r\n]*?;/),
  definition(/const hasPendingOCR=[^\r\n]*?;/),
  definition(/const ocrModified=[^\r\n]*?;/),
  '({modified:ocrModified(),pending:!!hasPendingOCR()})'
].join('\n');

function check(flat,applied=false){
  const result=vm.runInNewContext(code,{ocr:{applied,flat},canAddOCR:l=>!l.existing});
  return {modified:result.modified,pending:result.pending};
}
const line=(text,original='original',extra={})=>({text,original,visible:false,preview:false,...extra});

test('blanking every row is a modification with nothing to add',()=>{
  assert.deepEqual(check([line(''),line('  ')]),{modified:true,pending:false});
});

test('partly blanked, corrected and visible rows are modifications',()=>{
  assert.deepEqual(check([line(''),line('original')]),{modified:true,pending:true});
  assert.deepEqual(check([line('corrected')]),{modified:true,pending:true});
  assert.deepEqual(check([line('original','original',{visible:true})]),{modified:true,pending:true});
});

test('untouched, empty and preview rows are not modifications',()=>{
  assert.deepEqual(check([line('original')]),{modified:false,pending:true});
  assert.deepEqual(check([]),{modified:false,pending:false});
  assert.deepEqual(check([line('','original',{preview:true})]),{modified:false,pending:false});
});

test('applied rows are not modifications',()=>{
  assert.deepEqual(check([line(''),line('corrected')],true),{modified:false,pending:false});
});
