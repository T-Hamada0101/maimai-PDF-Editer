const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const vm=require('node:vm');

function source(file,start){
  const text=fs.readFileSync(path.join(__dirname,'..','ui',file),'utf8').replace(/\r\n/g,'\n');
  const from=text.indexOf(start);
  assert.notEqual(from,-1,start);
  const end=text.indexOf('\n}',from);
  assert.notEqual(end,-1,start);
  return text.slice(from,end+2);
}

const line=(text,existing=false)=>({index:0,text,original:text,visible:false,existing});
const review=(page,lines)=>({page,opts:{page},lines});
const context=vm.createContext({
  state:{doc:{extract:true,protected:false}},
  ocr:{applied:false,pages:new Map([
    [2,review(2,[line('two')])],
    [3,review(3,[line('  ')])],
    [4,review(4,[line('existing',true)])],
    [5,review(5,[line('five')])]
  ])},
  excludedAuto:new Set(),background:null,nextReviewId:0,
  canAddOCR:l=>!l.existing,changed:()=>false,
  bridgeMeta:()=>({guiVersion:1,rev:7,sizes:[]}),
  handleBridgeOCR:async op=>{
    if(op!=='ocrApply')return {value:op};
    // Applying discards the drafts, so the pages must be captured first.
    context.ocr.pages.clear();
    context.ocr.applied=true;
  }
});
vm.runInContext([
  source('ocr-save.js','function snapshotDraft('),
  source('ocr-save.js','function snapshotOCR('),
  source('gui-bridge.js','async function bridgeExecute(')
].join('\n'),context);

const plain=value=>JSON.parse(JSON.stringify(value));
(async()=>{
  assert.deepEqual(plain(await context.bridgeExecute('ocrList',{})),{value:'ocrList'});
  assert.deepEqual(plain(await context.bridgeExecute('ocrApply',{})),
    {guiVersion:1,rev:7,sizes:[],ocrPages:[2,5]});
})().catch(error=>{console.error(error);process.exitCode=1});
