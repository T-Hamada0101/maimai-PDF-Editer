'use strict';
const test=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const vm=require('node:vm');

const source=fs.readFileSync(path.join(__dirname,'..','ui','ocr-save.js'),'utf8');
const match=source.match(/^async function saveDocument\([\s\S]*?^}/m);
assert.ok(match,'saveDocument not found');

function setup({pages,plan,reply,choice=1}){
  const calls=[],requests=[],natives=[];
  const doc={file:'a.pdf',rev:4,dirty:false,protected:false};
  const ocr={
    applied:false,flat:[],
    pages:new Map(pages.map(page=>[page,{page,reviewId:page,lines:[{text:''}]}]))
  };
  const context={
    state:{doc,settings:{askAutoOCR:false},page:1},ocr,background:null,tab:{},
    excludedAuto:new Set([9]),
    $:()=>({checked:true}),
    el:()=>({append(){}}),
    hasPendingOCR:()=>false,editModified:()=>false,
    ocrModified:()=>ocr.pages.size>0,unsaved:()=>ocr.pages.size>0,
    canAddOCR:()=>true,pageSpec:list=>list.join(','),stem:()=>'a',
    snapshotOCR:()=>({manual:[...ocr.pages.keys()],automatic:[]}),
    request:async(op,body)=>{
      requests.push({op,body});
      return op==='ocrPlan'?plan:reply;
    },
    native:async(op,body)=>{natives.push({op,body});},
    indexOCR:()=>calls.push('index'),
    resetOCR:()=>{calls.push('reset');ocr.pages.clear();},
    updateTabLabel(){},active:()=>false
  };
  vm.createContext(context);
  vm.runInContext(match[0],context);
  const owner={busy:(_,run)=>run(),promptUser:async()=>choice};
  return {context,ocr,calls,requests,natives,save:closing=>context.saveDocument(closing,owner)};
}

const blankPlan=(skipped=[],uncertain=[])=>({ticket:7,lines:0,pages:0,complete:0,skipped,uncertain,noHint:false});

test('partial retirement rebuilds the table and keeps unresolved drafts',async()=>{
  const meta={file:'a.pdf',rev:4};
  const s=setup({pages:[1,2,3],plan:blankPlan([2],[3]),reply:{meta,ocrRetired:[1]}});
  assert.equal(await s.save(false),true);
  const body=s.requests.find(r=>r.op==='save').body;
  assert.equal(body.ocrTicket,7);
  assert.deepEqual([...body.ocrUnresolved],[2,3]);
  assert.deepEqual([...s.ocr.pages.keys()],[2,3]);
  assert.deepEqual([...s.context.excludedAuto],[9,1]);
  assert.deepEqual(s.calls,['index']);
  assert.equal(s.context.state.doc,meta);
});

test('retiring the last draft resets OCR and keeps exclusions',async()=>{
  const s=setup({pages:[1],plan:blankPlan(),reply:{meta:{file:'a.pdf',rev:4},ocrRetired:[1]}});
  assert.equal(await s.save(false),true);
  assert.equal(s.ocr.pages.size,0);
  assert.deepEqual([...s.context.excludedAuto],[9,1]);
  assert.deepEqual(s.calls,['reset']);
});

test('a reply without retired pages leaves drafts alone',async()=>{
  const s=setup({pages:[1],plan:blankPlan(),reply:{meta:{file:'a.pdf',rev:4}}});
  assert.equal(await s.save(false),true);
  assert.deepEqual([...s.ocr.pages.keys()],[1]);
  assert.deepEqual([...s.context.excludedAuto],[9]);
  assert.deepEqual(s.calls,[]);
});

test('a cancelled save keeps drafts and cancels the ticket',async()=>{
  const s=setup({pages:[1],plan:blankPlan(),reply:null});
  assert.equal(await s.save(false),false);
  assert.deepEqual([...s.ocr.pages.keys()],[1]);
  assert.deepEqual([...s.context.excludedAuto],[9]);
  assert.deepEqual(s.calls,[]);
  assert.equal(s.natives.length,1);
  assert.equal(s.natives[0].op,'cancelOcrSave');
  assert.equal(s.natives[0].body.ticket,7);
});

test('closing does not treat modified blanks as automatic OCR only',async()=>{
  const s=setup({pages:[1],plan:blankPlan(),reply:{meta:{file:'a.pdf',rev:4},ocrRetired:[1]},choice:2});
  assert.equal(await s.save(true),true);
  assert.deepEqual(s.requests.map(r=>r.op),['ocrPlan','save']);
  assert.equal(s.requests[1].body.ocrTicket,7);
  assert.deepEqual(s.calls,['reset']);
});
