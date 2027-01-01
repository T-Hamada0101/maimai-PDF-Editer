'use strict';
// Run with: node tests/ocr_manual_angle.test.cjs
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const vm=require('node:vm');

const read=name=>fs.readFileSync(path.join(__dirname,'..','ui',name),'utf8').replace(/\r\n/g,'\n');
function extract(source,name){
  const match=new RegExp('^(?:async )?function '+name+'\\(','m').exec(source);
  assert.ok(match,'missing function '+name);
  const end=source.indexOf('\n}',match.index);
  assert.notEqual(end,-1,'unterminated function '+name);
  return source.slice(match.index,end+2);
}
const app=read('app.js'),save=read('ocr-save.js'),ocrSource=read('ocr.js');
const code=[
  extract(read('safety.js'),'resetSafety'),
  ...['loadMeta','mutate','visibleAngle'].map(n=>extract(app,n)),
  extract(save,'carryReview'),
  ...['recognitionOptions','recognitionKey','currentDraft'].map(n=>extract(ocrSource,n))
].join('\n');

function setup(manual,orient,mapping){
  const noop=()=>{};
  const state={doc:{rev:1,protected:false},epoch:0,frame:0,page:2,anchor:2,pages:new Set([2]),
    content:null,mode:'ocr',auto:true,angles:new Map([[1,180]]),autoAngles:new Map()};
  if(manual!=null)state.angles.set(2,manual);
  const ocr={applied:false,pages:new Map()};
  const elements={orient:{checked:orient},stage:{replaceChildren:noop},linkNotice:{hidden:false}};
  const context={state,ocr,reviewHistory:new Map(),excludedAuto:new Set(),structuredClone,
    safety:{input:['source'],pages:new Map([[2,{}]]),shown:new Set([2]),report:{pages:2}},
    safetyStatus:noop,clearTimeout,
    $:id=>elements[id],clamp:(n,a,b)=>Math.min(b,Math.max(a,n)),total:()=>4,
    editable:()=>true,losesCorrections:()=>false,snapshotOCR:()=>({}),
    busy:(_,run)=>run(),
    request:async()=>({rev:2,protected:false,ocrReview:{manual:mapping,detached:[],excluded:[]}}),
    resetOCR:()=>{ocr.pages.clear();ocr.applied=false;},ocrTurn:()=>undefined,
    renderAfterChange:async()=>{}};
  for(const name of ['resetSearch','forgetText','resetEdit','resetArtwork','invalidateImages',
    'resetView','drawThumbs','newIndex','indexOCR','layout','refreshTools'])context[name]=noop;
  vm.createContext(context);
  vm.runInContext(code,context);
  const opts=context.recognitionOptions(2,'m');
  const draft={reviewId:1,page:2,opts,key:context.recognitionKey(opts),lines:[{page:2}]};
  ocr.pages.set(2,draft);
  return {context,state,draft};
}

(async()=>{
  for(const page of [2,3])for(const manual of [0,90,270]){
    const {context,state,draft}=setup(manual,true,[[page,1]]);
    assert.equal(await context.mutate('blank'),true);
    assert.equal(context.safety.pages.size,0);
    assert.equal(context.safety.shown.size,0);
    assert.equal(context.safety.report,null);
    assert.deepEqual([...context.safety.input],['source']);
    assert.deepEqual([...state.angles],[[page,manual]]);
    assert.equal(context.currentDraft(context.recognitionOptions(page,'m')),draft);
    // An explicit angle, including 0, still wins over automatic orientation.
    state.autoAngles.set(page,180);
    assert.equal(context.visibleAngle(page),manual);
  }

  for(const orient of [true,false]){
    const {context,state,draft}=setup(undefined,orient,[[3,1]]);
    await context.mutate('blank');
    assert.equal(state.angles.size,0);
    assert.equal(context.currentDraft(context.recognitionOptions(3,'m')),draft);
    state.autoAngles.set(3,90);
    assert.equal(context.visibleAngle(3),90);
  }

  // A draft that was not carried must not leave its angle behind.
  const {context,state}=setup(90,true,[]);
  await context.mutate('delete');
  assert.equal(state.angles.size,0);

  console.log('ocr manual angle: ok');
})().catch(error=>{console.error(error);process.exitCode=1;});
