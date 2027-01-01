// One queue per revision and orientation/model selection. Only page numbers
// and progress live here. Recognition data stays in the document worker.
let background=null;
let indexAfter=0;
for(const event of ['pointerdown','keydown','input','wheel']){
  listen(document,event,()=>{indexAfter=performance.now()+650},{capture:true,passive:true});
}
function indexOptions(){
  return {model:model(),orient:$('orient').checked,turns:Object.fromEntries(state.angles)};
}
function indexAvailable(){return state.doc?.extract&&!state.doc.protected}
// Only an actual automatic result or a saved PDF completes a page. Excluding
// a page stops new work, but keeps a previously published index searchable.
function indexTarget(job){return total()-job.skipped.size}
function setIndexExcluded(page,excluded){
  if(excluded)excludedAuto.add(page);else excludedAuto.delete(page);
  const job=background;
  if(!job||job.done.has(page))return;
  if(excluded){
    job.failed.delete(page);job.skipped.add(page);
  }else{
    job.skipped.delete(page);job.cursor=Math.min(job.cursor,page);
  }
}
function markIndexed(job,page){
  job.skipped.delete(page);job.failed.delete(page);
  job.done.add(page);
  if(!job.saved.has(page))job.automatic.add(page);
}
async function refreshIndex(job){
  // Status only joins jobs that have already finished. Polling is suspended
  // on inactive tabs, so also use this snapshot immediately before saving.
  const info=await request('ocrStatus',indexOptions());
  if(job!==background)return;
  for(const page of info.automatic)markIndexed(job,page);
  job.current=info.pending||0;
  job.bytes=Math.max(job.bytes,info.bytes);
  if(searchJob)for(const page of info.automatic){
    if(job!==background||!searchJob)return;
    await extendSearch(page);
  }
}
function newIndex(newFile=false){
  const paused=!newFile&&!!background?.paused;
  clearTimeout(background?.timer);
  background=null;
  if(!indexAvailable()){paintIndex();return}
  const saved=new Set(state.doc.ocrSaved);
  const skipped=new Set([...excludedAuto].filter(p=>!saved.has(p)));
  const job=background={saved,skipped,done:new Set(saved),automatic:new Set(),failed:new Set(),cursor:1,current:0,bytes:0,
    paused,limit:false,error:'',consecutive:0,checking:true,timer:0,running:false};
  paintIndex();
  job.initial=refreshIndex(job).catch(e=>{
    if(job===background){job.paused=true;job.error=e.message}
  }).finally(()=>{
    if(job!==background)return;
    job.checking=false;paintIndex();scheduleIndex(job,newFile?1800:650);
  });
}
function indexSettingsChanged(){
  resetSearch();drawLayers();
  newIndex();
}
// An output preview suspends the queue, not the user's automatic OCR setting.
// Keep polling a page already in flight so its result remains available.
function indexDeferred(mode=state.mode){return mode==='convert'||mode==='print'}
function indexModeChanged(before){
  if(!background||indexDeferred(before)===indexDeferred())return;
  paintIndex();
  scheduleIndex(background,background.current?180:650);
}
function scheduleIndex(job,delay){
  if(!active()||!job||job!==background||job.running||job.checking)return;
  clearTimeout(job.timer);
  if(!job.current&&(indexDeferred()||job.paused||job.limit||job.done.size+job.failed.size===indexTarget(job)))return;
  job.timer=setTimeout(()=>advanceIndex(job),delay);
}
function nextIndexPage(job){
  const needed=p=>p>0&&p<=total()&&!job.done.has(p)&&!job.skipped.has(p)&&!job.failed.has(p);
  for(const p of [state.page,...opening(),state.page+1])if(needed(p))return p;
  while(job.cursor<=total()&&!needed(job.cursor))job.cursor++;
  return job.cursor<=total()?job.cursor:0;
}
async function advanceIndex(job){
  if(!active()||job!==background||job.running)return;
  if(!job.current&&(indexDeferred()||job.paused||job.limit))return;
  if(state.cmd||!usable()||document.hidden||$('dialog').open||dragging||
     !job.current&&(performance.now()<indexAfter||reads.size||thumbBusy||thumbQueue.size||
       searchJob?.reading)){
    scheduleIndex(job,450);return;
  }
  const poll=!!job.current;
  const page=job.current||nextIndexPage(job);
  if(!page){paintIndex();return}
  job.current=page;job.running=true;
  if(!poll)paintIndex();
  try{
    const opts=recognitionOptions(page,model());
    const last=indexDeferred()||job.paused||job.done.size+job.failed.size+1>=indexTarget(job);
    const result=await request('ocrPrime',{...opts,poll,last});
    if(job!==background)return;
    job.bytes=result.bytes;
    if(result.status==='pending')return;
    job.current=0;
    if(result.status==='limit')job.limit=true;
    if(result.status==='ready'||result.status==='saved'){
      if(result.status==='saved')job.saved.add(page);
      markIndexed(job,page);
      job.consecutive=0;
      if(state.term)extendSearch(page);
    }
  }catch(e){
    if(job!==background)return;
    job.current=0;
    if(job.skipped.has(page))return;
    job.failed.add(page);job.error=e.message;
    if(++job.consecutive>=3)job.paused=true;
  }finally{
    if(job===background){
      job.running=false;
      // Polling an unchanged page needs no DOM work. Check input and
      // foreground requests again before starting the next idle page.
      if(!job.current)paintIndex();
      scheduleIndex(job,job.current||job.consecutive?180:16);
    }
  }
}
async function readOCR(opts){
  const job=background;
  const result=await request('ocr',opts);
  if(job&&job===background&&!result.displayOnly)job.bytes=Math.max(job.bytes,result.cacheBytes||0);
  return result;
}
function toggleIndex(){
  const job=background;
  if(!job||indexDeferred()||job.limit||job.done.size===indexTarget(job))return;
  if(job.paused||job.failed.size+job.done.size===indexTarget(job)){
    job.failed.clear();job.cursor=1;job.consecutive=0;job.error='';job.paused=false;
  }else job.paused=true;
  paintIndex();scheduleIndex(job,50);
}

function paintIndex(){
  const job=background,foot=$('indexFoot'),panel=$('indexPanel');
  foot.hidden=panel.hidden=!job;
  if(!job){
    foot.title=panel.title='';$('indexCount').textContent=$('indexProgress').textContent='';
    return;
  }
  const n=job.done.size,all=indexTarget(job),done=n===all,retry=!done&&job.failed.size+n===all;
  const deferred=indexDeferred(),disabled=done||job.limit||deferred;
  const phase=!all?'対象なし':done?'完了':job.limit?'上限':retry?'未完了':job.paused?'停止中':job.current?'認識中':'待機中';
  const label=!all?'対象なし':done?'検索準備完了':job.limit?'メモリ上限で停止':retry?'未完了':job.paused?
    (job.current?'このページで停止':'停止中'):job.current?job.current+' ページを認識中':'待機中';
  const action=disabled?phase:retry?'再試行':job.paused?'再開':'一時停止';
  const detail=['検索用OCR　'+label,'自動OCRの処理済みページ　'+n+' / '+all+' ページ',
    'PDF に反映済み　'+job.saved.size+' ページ（自動OCRを省略）',
    '結果キャッシュの概算　'+readable(job.bytes)+'（全モデル）',
    'メモリ上の認識結果は文書を閉じると破棄します。'];
  if(job.skipped.size)detail.push('自動OCRの対象外　'+job.skipped.size+' ページ');
  if(job.failed.size)detail.push('失敗したページ　'+pageSpec([...job.failed]));
  if(job.error)detail.push(job.error);
  if(job.limit)detail.push('手動の認識と検索は引き続き利用できます。');
  if(deferred&&!done&&!job.limit&&!job.paused&&!retry)
    detail.push('変換・印刷プレビューを離れると、未認識のページから再開します。');
  if(!disabled)detail.push('クリックで'+action);
  const count=all?n+' / '+all:'対象なし';
  foot.title=panel.title=detail.join('\n');
  foot.dataset.state=!all?'waiting':done?'done':deferred?'waiting':job.limit||job.paused||retry?'stopped':'active';
  $('indexCount').textContent=(job.saved.size===total()?'検索用文字あり':'検索用OCR')+(deferred&&!done?'':' '+count);
  $('indexAction').textContent=!all?'':done?'✓':action;
  $('indexProgress').textContent='自動OCR　'+count+(job.limit||retry?'　'+action:job.paused&&!done?'　停止中':'');
  $('indexToggle').checked=!job.paused&&!job.limit&&!retry;
  $('indexToggle').disabled=done||job.limit;
  foot.setAttribute('aria-disabled',String(disabled));
  foot.setAttribute('aria-label','検索用OCR '+(all?count+' ページ　'+action:count));
  foot.style.setProperty('--percent',(all?n/all*100:0)+'%');
  const status=$('searchProgress');
  if(searchJob)updateSearch(searchJob);
  if(status&&!searchJob?.reading)status.textContent='OCR '+(all?count+' ページ '+phase:count);
  if(state.mode==='ocr'&&!ocr.pages.has(state.page)&&!ocr.selecting)
    $('ocrInfo').textContent=state.page+' ページ　'+pageIndexLabel();
}
function pageIndexLabel(){
  if(!background)return '未認識';
  if(background.saved.has(state.page))return 'PDF に反映済み。手動で再認識できます';
  if(background.done.has(state.page))return '認識済み。「このページを認識」で結果を表示';
  if(background.current===state.page)return '自動認識中';
  if(background.skipped.has(state.page))return '自動OCRの対象外。手動で再認識できます';
  return '未認識';
}
actions.toggleIndex=toggleIndex;
