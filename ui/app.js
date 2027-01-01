// This module and the tools below are instantiated once per document.
const active=()=>tab===activeTab;
const $=id=>active()?document.getElementById(id):tab.root.querySelector('#'+CSS.escape(id));
const all=(s,p=tab.root)=>Array.from(p.querySelectorAll(s));
function listen(target,name,fn,options={}){
  tab.bindings.push(signal=>target.addEventListener(name,fn,{...options,signal}));
}
const clamp=(v,a,b)=>Math.min(b,Math.max(a,v));
const icon=k=>'<svg class="ico" aria-hidden="true"><use href="#i-'+k+'"/></svg>';
function icons(root=tab.root){
  for(const el of all('[data-i]',root)){
    el.insertAdjacentHTML('afterbegin',icon(el.dataset.i));
    el.removeAttribute('data-i');
    if(!el.textContent.trim()&&el.title)el.setAttribute('aria-label',el.title);
  }
}
const el=(name,cls='',txt='')=>{const node=document.createElement(name);node.className=cls;node.textContent=txt;return node};
const button=(act,label='',glyph='',cls='')=>{
  const node=el('button',cls,label);
  if(act)node.dataset.act=act;
  if(glyph)node.insertAdjacentHTML('afterbegin',icon(glyph));
  return node;
};
const findButton=act=>tab.root.querySelector('button[data-act="'+act+'"]')||header.querySelector('button[data-act="'+act+'"]');
const on=(act,flag)=>all('button[data-act="'+act+'"]').forEach(b=>{b.classList.toggle('on',!!flag);b.setAttribute('aria-pressed',!!flag)});
const off=(act,flag)=>all('button[data-act="'+act+'"]').forEach(b=>b.disabled=!!flag);
const sleep=ms=>new Promise(r=>setTimeout(r,ms));
const paint=()=>new Promise(resolve=>requestAnimationFrame(resolve));
const mm=72/25.4;
const labels={read:'閲覧',text:'文字編集',image:'画像編集',ocr:'OCR',pages:'ページ編集',convert:'変換',print:'印刷プレビュー'};
const state={
  doc:null,page:1,mode:'read',last:'text',rail:true,drawer:false,home:true,deskFocus:'work',widths:{},
  pages:new Set([1]),anchor:1,grid:true,book:false,cover:true,rtl:false,hand:true,
  fit:'page',zoom:1,x:0,y:0,angles:new Map(),autoAngles:new Map(),auto:false,
  content:null,hit:null,hits:[],term:'',hitIndex:0,epoch:0,frame:0,cmd:null,settings:null
};
const actions={};
function native(op,body={},files){
  return new Promise((resolve,reject)=>{
    if(tab.closed)return reject(new Error('文書は閉じられました。'));
    const id=++nextRequest;
    const msg={...body,op,id,tab:tab.id};
    if(op==='render'&&sharedPreviewEnabled(state.settings))msg.sharedPreview=true;
    if(new TextEncoder().encode(JSON.stringify(msg)).length>15*1024*1024){
      reject(new Error('データ量が多すぎます。ページを分けて操作してください。'));return;
    }
    const slot={resolve,reject};
    if(msg.sharedPreview){
      const epoch=state.epoch;
      slot.retry=()=>{
        if(epoch!==state.epoch)return reject(new Error('文書が変更されています。'));
        native(op,body).then(resolve,reject);
      };
    }
    pending.set(id,slot);
    try{
      if(files)chrome.webview.postMessageWithAdditionalObjects(msg,files);
      else chrome.webview.postMessage(msg);
    }catch(e){pending.delete(id);reject(e);}
  });
}
const request=(op,body={})=>native(op,{rev:state.doc?.rev,...body});
let toastTimer;
function toast(text,ms=3700){
  clearTimeout(toastTimer);
  $('toast').textContent=text;$('toast').hidden=!text;
  if(text)toastTimer=setTimeout(()=>{$('toast').hidden=true},ms);
}
function promptUser(title,body,choices=['キャンセル','続行'],large=false){
  if(!active())return Promise.resolve(0);
  const d=$('dialog');
  if(d.open)return Promise.resolve(0);
  d.classList.toggle('licenses',large);
  d.classList.toggle('guide',body instanceof DocumentFragment);
  d.querySelector('h2').textContent=title;
  d.querySelector('.description').replaceChildren(body);
  d.querySelector('.description').scrollTop=0;
  const list=d.querySelector('.choices');list.replaceChildren();
  choices.forEach((name,i)=>{
    const b=button('',name,'',i===choices.length-1?'primary':'');
    b.onclick=()=>d.close(String(i));
    list.append(b);
  });
  return new Promise(resolve=>{
    d.returnValue='0';
    d.onclose=()=>resolve(Number(d.returnValue)||0);
    d.showModal();
    list.firstChild.focus();
  });
}
async function run(fn){
  try{return await fn()}
  catch(e){await promptUser('操作を完了できませんでした',String(e.message||e),['閉じる']);}
}
function busyInfo(text){$('busyText').textContent=text}
async function busy(text,fn,cancelable=false){
  if(state.cmd)throw new Error('現在の処理が終わるまでお待ちください。');
  const task=state.cmd={cancel:false,print:cancelable==='print'};
  $('desk').inert=true;$('bar').inert=true;$('printOnlyBar').inert=true;
  busyInfo(text);toast('');$('cancel').hidden=!cancelable;$('cancel').disabled=false;
  const show=setTimeout(()=>{$('busy').hidden=false},220);
  try{return await fn(task)}
  finally{clearTimeout(show);$('busy').hidden=true;state.cmd=null;$('desk').inert=false;$('bar').inert=false;$('printOnlyBar').inert=false;setTimeout(pumpThumbs,0)}
}
function cancelTask(){
  if(!state.cmd||$('cancel').hidden)return;
  state.cmd.cancel=true;$('cancel').disabled=true;busyInfo('処理を中止しています…');
  if(state.cmd.print)native('cancelPrint').catch(()=>{});
  if(state.cmd.inspection)state.cmd.inspection.native('cancelPrint').catch(()=>{});
}
function usable(){return active()&&state.doc&&!state.home}
function editable(){return usable()&&!state.doc.protected}
function total(){return state.doc?.sizes.length||0}
function size(page=state.page){return state.doc.sizes[page-1]}
function points(page=state.page){const s=size(page);return [s.w*mm,s.h*mm]}
function stem(){return (state.doc?.file||'文書').replace(/\.pdf$/i,'')}
function readable(bytes){return bytes<1048576?(bytes/1024).toFixed(1)+' KB':(bytes/1048576).toFixed(2)+' MB'}
function allPages(){return Array.from({length:total()},(_,i)=>i+1)}
function sortedSelection(){return [...state.pages].sort((a,b)=>a-b)}
function pageSpec(pages){
  let result=[];
  for(let i=0;i<pages.length;i++){
    const a=pages[i];while(pages[i+1]===pages[i]+1)i++;
    result.push(a===pages[i]?String(a):a+'-'+pages[i]);
  }
  return result.join(',');
}
function parsePages(text){
  const pages=new Set();
  const clean=text.normalize('NFKC').trim().replace(/[、，]/g,',').replace(/[〜~−–ー]/g,'-');
  if(!clean)return allPages();
  for(const part of clean.split(',')){
    const match=/^\s*(\d+)(?:\s*-\s*(\d+))?\s*$/.exec(part);
    if(!match||Number(match[1])<1||Number(match[2]||match[1])>total()||Number(match[1])>Number(match[2]||match[1]))throw new Error('ページを「1-3,5」のように指定してください。');
    for(let n=Number(match[1]);n<=Number(match[2]||match[1]);n++)pages.add(n);
  }
  return [...pages].sort((a,b)=>a-b);
}
function title(){
  if(!active())return;
  const doc=state.doc;
  if(state.home||state.mode!=='pages'||!state.grid)releaseThumbReaders();
  $('desk').hidden=!usable();$('welcome').hidden=!!usable();
  syncTabs();$('resume').hidden=!doc;
  $('dropHint').textContent=doc?'PDF を新しいタブで開く':'PDF をドロップして開く';
  $('openButton').title=(doc?'PDF を新しいタブで開く':'PDF を開く')+'  Ctrl+O';
  $('homeButton').classList.toggle('on',!!state.home);
  $('homeButton').setAttribute('aria-pressed',state.home);
  if(doc){
    $('resume').textContent='文書に戻る　'+doc.file;$('resume').title=doc.file;
  }else{
    $('resume').textContent=$('resume').title='';
  }
  $('docInfo').textContent=usable()?total()+' ページ'+(doc.protected?'　／':doc.dirty?'　／　未保存の変更':''):'';
  $('protection').hidden=!usable()||!doc.protected;
  showPrintAccess();
  $('query').disabled=!usable()||!doc?.extract;
  $('query').placeholder=usable()&&!doc.extract?'検索できません':'文書内を検索';
  $('query').title=usable()&&!doc.extract?'この文書は文字の抽出が制限されています':'Enter で次へ、Shift+Enter で前へ';
  for(const mode of Object.keys(labels)){
    on(mode,usable()&&state.mode===mode);
    off(mode,!allowMode(mode));
  }
  findButton('ocr').title=doc?.protected?'OCR（画面での確認のみ）':'OCR';
  const freeze=printOnly()&&state.mode==='print';
  off('save',!editable());off('undo',!usable()||!doc.undo||freeze);off('redo',!usable()||!doc.redo||freeze);
  off('search',!usable()||!doc.extract);off('thumbs',!usable());off('drawer',!usable());
  off('find',!usable()||!doc.extract);off('hand',!usable()||!doc.extract);
  on('thumbs',usable()&&state.rail);on('drawer',usable()&&state.drawer);
}
function focusZone(which){
  state.deskFocus=which;
  $('desk').dataset.focus=which;
}
function drawerKey(){
  return ['pages','ocr'].includes(state.mode)?state.mode:'other';
}
function layout(){
  title();
  if(!usable())return;
  const mode=state.mode;
  $('rail').hidden=!state.rail;
  $('drawer').hidden=!state.drawer;
  for(const s of all('#drawer section'))s.hidden=s.id!==mode;
  const grid=mode==='pages'&&state.grid,print=mode==='print';
  $('gridView').hidden=!grid;$('printView').hidden=!print;
  updateGridZoom(grid);
  $('viewport').hidden=grid||print;
  $('strip').hidden=print;
  $('floatBar').hidden=mode!=='read';
  $('work').querySelector('footer').hidden=grid;
  $('modeName').textContent=mode==='text'&&noteOnly()?'注釈':labels[mode];
  if(state.drawer){
    const key=drawerKey();
    const available=innerWidth-(state.rail?$('rail').offsetWidth:0)-(print?0:$('strip').offsetWidth)-270;
    const initial=mode==='ocr'?Math.min(555,Math.round(innerWidth*.445)):mode==='pages'?300:344;
    const width=clamp(state.widths[key]||initial,Math.min(available,mode==='ocr'?392:288),Math.min(available,900));
    $('drawer').style.setProperty('--drawer',Math.round(width)+'px');
    $('drawer').classList.toggle('narrow',width<505);
  }
  if(!state.drawer&&state.deskFocus==='drawer'||!state.rail&&state.deskFocus==='rail')focusZone('work');
  updatePageControls();
}
function updatePageControls(){
  const mode=state.mode,print=mode==='print';
  updateTrail();
  if(document.activeElement!==$('pageNo'))$('pageNo').value=state.page;
  $('total').textContent=total();
  const s=size();
  $('measure').textContent=print?'A4':Number(s.w.toFixed(1))+' × '+Number(s.h.toFixed(1))+' mm';
  off('prev',step(-1)===state.page);off('next',step(1)===state.page);
  on('auto',state.auto);on('hand',state.hand);on('book',state.book);
  $('zoomControl').hidden=print;
  if(mode==='pages')pageTools();
  updateThumbSelection();
}
function showResults(show){
  $('results').hidden=!show;
  $('query').setAttribute('aria-expanded',show);
}
function resetSearch(){
  searchJob=null;
  if(state.hit)for(const mark of all('#stage .hit'))mark.remove();
  state.term='';state.hits=[];state.hit=null;state.hitIndex=-1;
  showResults(false);$('results').replaceChildren();$('status').textContent='';
}
function resetView(){
  state.x=0;state.y=0;state.zoom=1;state.fit='page';
  updateFitButton();
}
function loadMeta(meta,page,reset=true,newFile=false,change=null){
  resetSafety(newFile?meta.inputReview?.notes||[]:[...new Set([...safety.input,...meta.insertWarnings||[]])]);
  if(meta.inputReview?.report)safety.report=meta.inputReview.report;
  if(newFile)reviewHistory.clear();
  state.doc=meta;state.epoch++;state.frame++;
  state.page=clamp(page,1,total());state.anchor=state.page;state.pages=new Set([state.page]);
  state.content=null;$('stage').replaceChildren();state.angles.clear();state.autoAngles.clear();
  resetSearch();forgetText();resetEdit();resetArtwork();invalidateImages(meta,change);
  if(reset)resetView();
  drawThumbs(!!change);newIndex(newFile);
}
function unsaved(){
  return !!state.doc&&!state.doc.protected&&(state.doc.dirty||ocrModified()||editModified()||
    ($('includeOCR').checked&&hasPendingOCR()));
}
async function confirmLoss(targets){
  if(state.cmd){toast('処理中です。終了後にもう一度操作してください。');return false}
  for(const target of targets){
    if(!await target.saveDocument(true,tab))return false;
  }
  return true;
}
async function openDoc(kind='open',files){
  // A cancelled picker or an unreadable PDF must leave the current tab intact.
  // Reuse the home tab only while it has no document.
  const target=state.doc?makeTab():tab;
  let meta=await busy('PDF を開いています…',async()=>{
    try{return await target.native(kind,{},files)}
    catch(error){
      await target.native('close').catch(()=>{});
      throw error;
    }
  });
  if(meta?.reviewTicket!=null){
    let accepted=false;
    try{meta=await reviewedInput(target,meta);accepted=!!meta}
    finally{if(!accepted)await target.native('close').catch(()=>{})}
  }
  if(!meta)return;
  if(target!==tab){openTabs.push(target);mountTab(target)}
  await target.loadDocument(meta);
}
async function loadDocument(meta){
  clearJobUi();
  excludedAuto.clear();$('includeOCR').checked=true;
  if(meta.printOnly)rememberControls();
  state.home=false;state.mode='read';state.drawer=false;state.auto=false;state.hand=true;state.last=meta.printOnly?'print':meta.protected?'ocr':'text';
  resetExport();
  $('query').value='';resetOCR();loadMeta(meta,1,true,true);
  focusZone('work');layout();
  await Promise.all([render(),native('caption',{file:meta.file})]);
}
function suspend(){
  if(state.doc)native('linkCancel').catch(()=>{});
  updateTabLabel(tab);
  releaseThumbReaders();
  clearTimeout(renderTimer);clearTimeout(background?.timer);
  state.frame++;space=false;dragging=null;
  closeMenu();showResults(false);toast('');
  $('drag').hidden=true;
  tab.scroll=all('#thumbs,#grid,#drawer section,#drawer .table,#printOptions,textarea')
    .filter(n=>n.scrollTop||n.scrollLeft).map(n=>[n,n.scrollLeft,n.scrollTop]);
}
async function resumeView(){
  state.home=false;
  layout();
  for(const [node,x,y] of tab.scroll)node.scrollTo(x,y);
  tab.scroll=[];
  tab.wake?.();tab.wake=null;
  scheduleIndex(background,background?.current?0:650);
  scheduleThumbs(false);
  if(state.mode==='convert')refreshArtwork();
  await native('caption',{file:state.doc.file});
  if(!active())return;
  if(state.mode==='print'&&!printPlan&&!printUncommitted)return replan();
  await render();
}
function clearDocument(){
  resetSafety();
  forgetBridge();
  excludedAuto.clear();reviewHistory.clear();
  state.epoch++;state.frame++;state.doc=null;state.home=true;state.content=null;
  state.autoAngles.clear();state.angles.clear();state.pages.clear();
  clearJobUi();
  resetOCR();resetEdit();resetSearch();forgetText();resetArtwork();invalidateImages();newIndex();
  for(const id of ['thumbs','grid','stage'])$(id).replaceChildren();
  toast('');tab.wake?.();tab.wake=null;
  tab.file=tab.dirty=null;tab.scroll=[];
  tab.node?.remove();tab.node=tab.select=tab.close=null;
}
async function closeDoc(action='close',target=tab){
  if(state.doc?.printOnly&&state.cmd?.print){
    // End the native transaction before detaching its worker and UI.
    if(state.cmd.closeAfter!=='quit')state.cmd.closeAfter=action;
    cancelTask();return;
  }
  const quit=action==='quit';
  if(!await confirmLoss(quit?openTabs:[target]))return;
  if(quit){await native('quit');return}
  if(!target.state.doc)return;
  await busy('文書を閉じています…',()=>target.native('close'));
  target.clearDocument();
  if(openTabs.length===1){
    title();await native('caption');return;
  }
  const index=openTabs.indexOf(target);
  openTabs.splice(index,1);
  target.closed=true;
  target.resize.disconnect();
  if(target!==tab){syncTabs();return}
  const next=openTabs[Math.min(index,openTabs.length-1)];
  mountTab(next);
  await next.resumeView();
}
async function saveAs(){
  if(!editable())return;
  return saveDocument(false,tab);
}
async function renderAfterChange(){
  try{
    if(state.mode==='print')await replan();else await render();
  }catch(error){
    // An accepted AI edit has already changed the worker and undo stack.
    // A preview failure must not cause the client to repeat the same edit.
    if(!tab.bridgeBusy)throw error;
    tab.bridgePreviewFailed=true;
  }
}
async function mutate(op,body={},page=state.page,commitOCR=null){
  if(!editable()&&!allowPrintChange(op,body))return false;
  if((op==='undo'||op==='redo')&&editModified()&&!await confirmEditLoss())return false;
  if(!commitOCR&&losesCorrections(op,body)&&!await promptUser('未反映の OCR 訂正があります','変更対象のページの認識結果と訂正がクリアされます。',['キャンセル','続行']))return false;
  let meta=await busy('変更を反映しています…',()=>request(op,{...body,ocrState:snapshotOCR()}));
  if(meta?.reviewTicket!=null)meta=await reviewedInput(tab,meta,true);
  if(!meta)return false;
  const restore=meta.protected?[]:carryReview(op,meta,!!commitOCR,body);
  delete meta.ocrOrigins;
  if(!commitOCR)resetOCR();
  loadMeta(meta,page,true,false,{op,body});
  if(restore.length){
    for(const item of restore){
      item.key=recognitionKey(item.opts);
      // loadMeta cleared the angles; 0 is an explicit choice, null/undefined is auto.
      if(item.opts.manual!=null)state.angles.set(item.page,item.opts.manual);
      ocr.pages.set(item.page,item);
    }
    indexOCR();
  }
  // Complete the draft transaction before input resumes or a render can fail.
  commitOCR?.();
  layout();refreshTools();
  await renderAfterChange();
  return true;
}
async function changeMode(mode){
  if(!usable()||findButton(mode)?.disabled)return;
  const before=state.mode;
  if(mode===before&&mode!=='read'){
    state.drawer=true;layout();return render();
  }
  if(printOnly()&&mode==='print'&&editModified()){
    if($(state.mode+'Form').querySelector('[data-act=applyObj]').disabled){
      return toast('入力中の文字と配置する範囲を確認してください。');
    }
    const choice=await promptUser('入力中の変更を印刷しますか？','反映した内容は今回の印刷にだけ使います。',['戻る','入力を破棄','反映して印刷へ']);
    if(!choice)return;
    if(choice===2){await applyObj();if(editModified())return}
  }else if(editModified()&&!await confirmEditLoss())return;
  if(ocr.selecting)selectOCRRegion(false);
  state.mode=mode;state.drawer=mode!=='read';
  indexModeChanged(before);
  if(mode==='text'&&state.content?.selection)state.content=null;
  if(state.drawer)state.last=mode;
  if(mode==='pages')state.grid=true;
  if(mode==='print'){printPlan=null;face=0}
  if(mode!=='read')state.hand=true;
  resetEdit();resetView();focusZone('work');layout();refreshTools();
  await render();
  if(mode==='print')await startPrint();
}
function refreshTools(){
  if(state.mode==='ocr')showOCR();
  if(state.mode==='convert')startConvert();
}

function spread(){return state.book&&state.mode==='read'}
function opening(page=state.page){
  if(!spread())return [page];
  const n=state.cover?page-page%2:page-(page+1)%2;
  const pair=[n,n+1].map(i=>i<1||i>total()?0:i);
  return state.rtl?pair.reverse():pair;
}
function step(direction){
  const ns=opening().filter(Boolean);
  const n=direction<0?Math.min(...ns)-1:Math.max(...ns)+1;
  return n<1||n>total()?state.page:n;
}
function setCurrentPage(n){
  if(n===state.page)return;
  if(ocr.selecting)selectOCRRegion(false);
  state.page=n;state.content=null;state.hit=null;state.x=state.y=0;
  resetEdit();
}
function selectPage(n,event={}){
  if(event.shiftKey){
    const lo=Math.min(n,state.anchor),hi=Math.max(n,state.anchor);
    if(!event.ctrlKey)state.pages.clear();
    for(let i=lo;i<=hi;i++)state.pages.add(i);
  }else if(event.ctrlKey){
    if(state.pages.has(n)&&state.pages.size>1){state.pages.delete(n);n=[...state.pages].at(-1);}
    else state.pages.add(n);
    state.anchor=n;
  }else{state.pages=new Set([n]);state.anchor=n}
  setCurrentPage(n);
}
async function go(n,event={},preserveLine=false,hit=null,direction=0){
  if(!usable()||state.cmd)return;
  n=clamp(Math.round(Number(n)||state.page),1,total());
  const deselect=event.ctrlKey&&!event.shiftKey&&state.pages.size>1&&state.pages.has(n);
  const discard=(n!==state.page||deselect)&&editModified();
  if(discard&&!await confirmEditLoss())return;
  const previous=viewPosition();
  selectPage(n,event);
  if(discard){updateTabLabel(tab);if(printOnly())printStatus()}
  recordMove(previous,direction);
  if(state.mode==='print'&&printPlan){
    const side=printPlan.faces.findIndex(pair=>pair.includes(state.page));
    if(side!==-1)face=side;
    else toast('このページは現在の印刷範囲に含まれていません。');
  }
  if(hit&&hit.page===state.page)state.hit=hit;
  if(!preserveLine&&state.mode==='ocr')selectPageLine();
  if(state.mode==='convert')updateExportRange();
  updatePageControls();
  if(state.mode==='ocr')showOCR();
  await render(!!event.key);
}
function visibleAngle(page){
  const auto=state.auto?state.autoAngles.get(page)||0:0;
  return (state.angles.get(page)??(state.mode==='ocr'?ocrTurn(page)??auto:auto)+360)%360;
}
function pageGeometry(n){
  const [w,h]=points(n||state.page);
  const angle=visibleAngle(n||state.page);
  return {n,w,h,angle,width:angle%180?h:w,height:angle%180?w:h};
}
let stageZoom=1;
function scaleStage(){
  const ratio=state.zoom/stageZoom;
  $('stage').style.transform='translate(-50%,-50%) translate('+state.x+'px,'+state.y+'px)'+
    (ratio===1?'':' scale('+ratio+')');
}
function paperSizes(){
  const v=$('viewport');
  const pages=opening().map(pageGeometry);
  const w=pages.reduce((a,b)=>a+b.width,0),h=Math.max(...pages.map(s=>s.height));
  const width=(v.clientWidth-24-4*(pages.length-1))/w;
  const factor=state.fit==='page'?Math.min(width,(v.clientHeight-26)/h):state.fit==='width'?width:state.zoom*96/72;
  state.zoom=Math.max(.01,factor*72/96);
  for(const s of pages){
    s.px=s.w*factor;s.py=s.h*factor;s.cw=s.width*factor;s.ch=s.height*factor;
  }
  $('scale').textContent=Math.round(state.zoom*100)+'%';
  return pages;
}
function layer(n=state.page){return $('stage').querySelector('[data-leaf="'+n+'"] .layers')}
const px=n=>n+'px';
function place(node,[x,y,r,b],page=state.page){
  const [w,h]=points(page);
  Object.assign(node.style,{left:(x/w*100)+'%',top:(y/h*100)+'%',width:(r-x)/w*100+'%',height:(b-y)/h*100+'%'});
}
// Do not enqueue page inspection for every intermediate page during a burst
// of keystrokes. The active display has priority, then its overlays.
async function inspectFrame(frame,read){
  if(displayRead)await displayRead.catch(()=>{});
  if(frame===state.frame)return read();
}
async function render(keyNavigation=false){
  if(!usable())return;
  clearTimeout(renderTimer);
  const frame=++state.frame;
  if(state.mode==='print')return drawPrint()
  if(state.mode==='pages'&&state.grid)return;
  // A command can synchronously advance more than once. Don't send the
  // first obsolete page to PDFium before the last command has run.
  await Promise.resolve();
  if(frame!==state.frame||!usable())return;
  if(keyNavigation&&state.mode==='read'&&!layer()){
    // Repeated page keys can span several event-loop turns. Commit the
    // latest page on the next paint, with the main view ahead of the rail.
    if(thumbQueue.size)scheduleThumbs(true);
    await paint();
    if(frame!==state.frame||!usable())return;
  }
  const pages=paperSizes();
  stageZoom=state.zoom;
  const old=new Map(all('.page',$('stage')).map(p=>[Number(p.dataset.leaf),p.querySelector('img')]));
  const children=[];
  const promises=[];
  for(const s of pages){
    const box=el('div','leaf');children.push(box);
    box.style.width=px(s.cw);box.style.height=px(s.ch);
    if(!s.n)continue;
    const page=el('div','page');page.dataset.leaf=s.n;
    Object.assign(page.style,{width:px(s.px),height:px(s.py),transform:'translate(-50%,-50%) rotate('+s.angle+'deg)'});
    const img=old.get(s.n)||new Image();img.alt='';
    const area=el('div','layers');page.append(img,area);box.append(page);
    let edge=Math.max(s.px,s.py)*Math.max(1.5,devicePixelRatio);
    if(s.n===1 && state.doc.startupEdge){
      const prepared=state.doc.startupEdge;
      delete state.doc.startupEdge;
      if(edge<=prepared && prepared<=edge*1.6)edge=prepared;
    }
    promises.push(displayRaster(s.n,edge,true,img,()=>frame===state.frame,true));
    if(state.auto&&!state.angles.has(s.n)&&!state.autoAngles.has(s.n)&&!(state.mode==='ocr'&&ocrTurn(s.n)!=null)){
      const epoch=state.epoch;
      inspectFrame(frame,async()=>{
        state.autoAngles.set(s.n,0);
        const info=await request('angle',{page:s.n,model:model()});
        if(epoch!==state.epoch)return;
        state.autoAngles.set(s.n,(360-info.angle)%360);
        if(state.auto&&info.angle&&opening().includes(s.n))run(render);
      }).catch(e=>{if(state.epoch===epoch)toast(e.message)});
    }
  }
  $('stage').replaceChildren(...children);
  if(state.fit==='width'&&!state.y)state.y=Math.max(0,(Math.max(...pages.map(s=>s.ch))-$('viewport').clientHeight+22)/2);
  scaleStage();drawLayers();
  if(state.mode==='image'){
    // A catalog may place every picture inside forms and contain thousands
    // of glyphs. Image selection does not require a text page.
    if(!edit.images){
      if(!edit.loading)editTools();
      promises.push(inspectFrame(frame,()=>loadImageBoxes(frame)));
    }
  }else if(state.mode==='text'||!state.hand||state.hit&&!state.hit.ocr){
    if(state.mode==='text'&&!state.content)editTools();
    for(const n of opening().filter(Boolean)){
      if(n===state.page&&state.content)continue;
      promises.push(inspectFrame(frame,async()=>{
        const selection=state.mode!=='text';
        const data=state.mode==='text'&&noteOnly()&&!state.doc.extract?{objects:[],boxes:[],text:''}:
          await pageData(state.mode==='text'&&!state.doc.extract?'editBounds':'content',{page:n,selection});
        if(frame!==state.frame)return;
        if(n===state.page){state.content={...data,selection};drawLayers()}
        else if(!state.hand)textLayer(n,data);
      }));
    }
  }
  if(state.mode==='text'&&state.content)editTools();
  try{await Promise.all(promises)}
  catch(e){if(frame===state.frame)throw e;}
  if(frame===state.frame)scheduleSafety(frame);
}
function textLayer(n,data){
  const area=layer(n);if(!area)return;
  const content=el('div','textLayer');
  for(let i=0;i<data.text.length;i++){
    const box=data.boxes[i];if(!box)continue;
    const ch=String.fromCodePoint(data.text.codePointAt(i));
    if(ch.length>1)i++;
    const span=el('span','',ch);
    place(span,box,n);
    span.style.fontSize=px(Math.max(1,(box[3]-box[1])*state.zoom*96/72));
    content.append(span);
  }
  area.append(content);
}
function drawLayers(){
  const area=layer();if(!area)return;
  area.replaceChildren();area.className='layers';
  if(state.mode==='ocr')drawRecognition(area);
  else if(state.mode==='convert')drawArtwork(area);
  else if(['text','image'].includes(state.mode))drawEdit(area);
  else if(!state.hand&&state.content)textLayer(state.page,state.content);
  if(state.hit?.ocr&&state.page===state.hit.page){
    for(const box of state.hit.boxes){
      const node=el('span','hit current');place(node,box);area.append(node);
    }
  }else if(state.hit&&state.content&&state.page===state.hit.page){
    // A short match may span an arbitrary run of whitespace or combining marks.
    for(let i=state.hit.start,count=0;i<state.hit.end&&count<1024;i++){
      if(/\s/.test(state.content.text[i]))continue;
      const box=state.content.boxes[i];if(!box)continue;
      const node=el('span','hit current');place(node,box);area.append(node);
      count++;
    }
  }
}
function zoom(factor,x=0,y=0,live=false){
  if(state.mode==='pages'&&state.grid)return resizeGrid(gridZoom+Math.sign(factor-1));
  const z=clamp(state.zoom*factor,.08,7);
  if(z===state.zoom&&state.fit==='manual')return;
  const ratio=z/state.zoom;
  state.x=(state.x-x)*ratio+x;state.y=(state.y-y)*ratio+y;
  state.zoom=z;state.fit='manual';updateFitButton();
  if(live&&layer()){
    // Keep the paper and all editing marks locked to the cursor. Render at
    // the final resolution once the wheel stops, not at every intermediate step.
    $('scale').textContent=Math.round(z*100)+'%';
    scaleStage();scheduleRender(26);return;
  }
  return render();
}
function updateFitButton(){
  const b=findButton('fit'),wide=state.fit==='width';
  if(b.dataset.fit===String(wide))return;
  b.dataset.fit=wide;b.innerHTML=icon(wide?'view':'width');
  b.title=wide?'ページ全体を表示  Ctrl+0':'幅に合わせる  Ctrl+2';
  b.setAttribute('aria-label',b.title);
}
function fit(type){
  if(state.mode==='pages'&&state.grid)return resizeGrid(0);
  state.x=state.y=0;state.zoom=1;state.fit=type;
  updateFitButton();
  return render();
}
async function toggleDrawer(){
  if(!state.drawer&&state.mode==='read')return changeMode(state.last);
  state.drawer=!state.drawer;
  layout();await render();
}
function clearAll(){
  resetView();state.auto=false;state.angles.clear();state.autoAngles.clear();state.book=false;state.hand=true;state.cover=true;state.rtl=false;indexSettingsChanged();layout();return render();
}

let menuOrigin;
function closeMenu(restore=false){
  $('menu').hidden=true;
  $('menuButton').setAttribute('aria-expanded','false');
  menuOrigin?.setAttribute('aria-expanded','false');
  if(restore)menuOrigin?.focus({preventScroll:true});
  menuOrigin=null;
}
function popup(kind,anchor){
  const fits=[['fitPage','ページ全体を表示','view','Ctrl+0'],['fitWidth','幅に合わせる','width','Ctrl+2']];
  const items=kind==='zoom'?[
    ...fits,null,...[50,75,100,125,150,200,300,400].map(n=>['zoomPreset',n+'%','',n===100?'Ctrl+1':'',n])
  ]:kind==='options'?[
    ...fits,
    ['actual','等倍','actual','Ctrl+1'],null,
    ['book','見開き表示',state.book?'check':'book'],['cover','表紙を単独で表示',state.cover?'check':'file'],
    ['rtl','右とじ',state.rtl?'check':'book'],['resetView','表示を初期化','undo']
  ]:[
    ['open','PDF を開く…','folder','Ctrl+O'],['save','別名で保存…','save','Ctrl+S'],['print','印刷プレビュー','print','Ctrl+P'],
    ['closeFile','文書を閉じる','x','Ctrl+W'],null,
    ['options','表示設定','view'],['theme','ダークモード',document.documentElement.classList.contains('dark')?'check':'moon'],
    ['askAutoOCR','自動OCRだけでも保存を確認',state.settings?.askAutoOCR?'check':'ocr'],
    ['shareAI','AI 連携（MCP）…','local'],
    ['help','操作ガイド','book','F1'],['about','バージョン情報','info'],null,['quit','終了','x','Alt+F4']
  ];
  if(!anchor?.offsetWidth)anchor=$('menuButton');
  menuOrigin=anchor;
  showResults(false);
  anchor.setAttribute('aria-expanded','true');
  const p=$('menu');p.replaceChildren();p.hidden=false;
  p.classList.toggle('zoomOptions',kind==='zoom');
  p.setAttribute('aria-label',kind==='zoom'?'表示倍率':kind==='options'?'表示設定':'メニュー');
  for(const item of items){
    if(!item){p.append(el('hr'));continue}
    const [act,name,glyph,key,percent]=item;
    const b=button(act,name,glyph);
    if(percent)b.dataset.percent=percent;
    if(kind==='zoom'){
      const current=percent?state.fit==='manual'&&Math.round(state.zoom*100)===percent:
        state.fit===(act==='fitWidth'?'width':'page');
      b.classList.toggle('on',current);b.setAttribute('aria-pressed',current);
    }
    if(key)b.append(el('small','',key));
    b.disabled=(['save','print'].includes(act)&&findButton(act).disabled)||(!state.doc&&act==='closeFile')||(!usable()&&act==='options');
    if(act==='shareAI')b.disabled=!editable()||!!guiShare;
    p.append(b);
  }
  const box=anchor.getBoundingClientRect();
  p.style.left=px(clamp(box.left,5,innerWidth-p.offsetWidth-8));
  p.style.top=px(clamp(kind==='zoom'?box.top-p.offsetHeight-4:box.bottom+2,5,innerHeight-p.offsetHeight-8));
  (p.querySelector('.on')||p.querySelector('button:enabled'))?.focus();
}
const foldSearch=text=>text.normalize('NFKC').toLowerCase().replace(/\s/g,'');
function* searchUnits(text){
  // NFKC can also compose adjacent Hangul jamo, including compatibility
  // forms. Keep the original search offsets for the complete syllable.
  let last;
  for(const part of text.matchAll(/.[\p{M}ﾞﾟ]*/gsu)){
    const normalized=part[0].normalize('NFKC');
    if(last&&/^[\u1161-\u1175\u11a8-\u11c2]/.test(normalized)){
      const joined=(last.normalized+normalized).normalize('NFC');
      if(joined.length<last.normalized.length+normalized.length){
        last.normalized=joined;last.end+=part[0].length;continue;
      }
    }
    if(last)yield last;
    last={normalized,start:part.index,end:part.index+part[0].length};
  }
  if(last)yield last;
}
const maxSearchHits=1000;
function findRange({text,folded},key){
  // No per-character offset table on the many pages without a match.
  const matches=[];
  if(!key)return matches;
  for(let i=0;matches.length<maxSearchHits;){
    i=folded.indexOf(key,i);if(i<0)break;
    matches.push({start:i,end:i+key.length});
    i+=key.length;
  }
  if(matches.length&&text!==folded){
    // PDFium supplies a box per UTF-16 unit. Keep half-width kana plus
    // voiced marks and supplementary characters intact when mapping back.
    let pos=0,at=0;
    for(const group of searchUnits(text)){
      const next=pos+group.normalized.toLowerCase().replace(/\s/g,'').length;
      if(next===pos)continue;
      while(at<matches.length&&matches[at].start<next){
        const hit=matches[at];
        if(hit.source===undefined)hit.source=group.start;
        if(hit.end>next)break;
        hit.start=hit.source;hit.end=group.end;
        delete hit.source;at++;
      }
      if(at===matches.length)break;
      pos=next;
    }
  }
  for(const hit of matches){
    const from=Math.max(0,hit.start-11);
    const excerpt=text.slice(from,hit.end+15).replace(/\s+/g,' ');
    hit.display=excerpt.length<=220?excerpt:excerpt.slice(0,219)+'…';
    hit.markStart=text.slice(from,hit.start).replace(/\s+/g,' ').length;
    hit.markEnd=hit.markStart+text.slice(hit.start,hit.end).replace(/\s+/g,' ').length;
  }
  return matches;
}
// Search results and temporary text are tied to this document revision.
// Cached searches reuse the folded string, never a previous query's hits.
let searchJob=null,scanSequence=0,matchSequence=0;
const nativeText=new Map();
let textBytes=0;
function forgetText(){
  nativeText.clear();textBytes=0;
}
function indexText(page,text){
  const entry={text,folded:foldSearch(text)};
  const bytes=2*(text.length+entry.folded.length);
  if(!state.doc.protected&&!nativeText.has(page)&&textBytes+bytes<=8*1024*1024){
    textBytes+=bytes;nativeText.set(page,entry);
  }
  return entry;
}
async function searchableText(job,page){
  if(nativeText.has(page))return nativeText.get(page);
  if(page===state.page&&state.content)return indexText(page,state.content.text);
  if(job.batch.has(page))return job.batch.get(page);
  if(job.parallel){
    job.started=true;
    const data=await request('searchText',{scan:job.scan,page});
    if(job!==searchJob)return;
    // The worker round trip already gave the browser a chance to paint.
    job.yieldAt=performance.now()+10;
    job.progress.textContent='検索 '+page+' / '+total();
    job.batch.clear();
    for(let i=0;i<data.length;i++)if(typeof data[i]==='string'){
      const n=page+i;
      job.batch.set(n,nativeText.get(n)||indexText(n,data[i]));
    }
    if(job.batch.has(page))return job.batch.get(page);
  }
  const {text}=await request('content',{page,detail:false});
  if(job===searchJob)return indexText(page,text);
}
function searchPanel(job,show){
  const results=$('results'),head=el('div','row');
  job.heading=el('strong','spring');
  const progress=job.progress=el('span','note');progress.id='searchProgress';
  head.append(job.heading,progress);
  for(const [name,glyph,label] of [['prevHit','up','前の結果'],['nextHit','down','次の結果'],['closeSearch','x','検索を閉じる']]){
    const b=button(name,'',glyph);b.title=label;b.setAttribute('aria-label',label);head.append(b);
  }
  job.scroll=el('div','scroll');job.empty=el('div','noHit');
  results.replaceChildren(head,job.empty,job.scroll);
  showResults(show);
  positionResults();paintIndex();updateSearch(job);
}
function positionResults(){
  const results=$('results');
  if(results.hidden)return;
  const b=$('searchBox').getBoundingClientRect();
  const top=b.bottom+6;
  results.style.top=px(top);results.style.right=px(Math.max(6,innerWidth-b.right));
  results.style.removeProperty('--room');
  if(!state.hit||!layer())return;
  const popup=results.getBoundingClientRect();
  let minTop=Infinity,maxBottom=0;
  for(const node of layer().querySelectorAll('.hit')){
    const r=node.getBoundingClientRect();
    if(r.left>=popup.right+8||r.right<=popup.left-8||r.top>=popup.bottom+8||r.bottom<=top-8)continue;
    minTop=Math.min(minTop,r.top);maxBottom=Math.max(maxBottom,r.bottom);
  }
  if(!maxBottom)return;
  const above=minTop-top-10;
  const below=maxBottom+10;
  // Keep the highlight visible even on the smallest supported viewport.
  if(above>=115)results.style.setProperty('--room',px(above-56));
  else if(below<innerHeight-145){
    results.style.top=px(below);results.style.setProperty('--room',px(innerHeight-below-88));
  }
}
function updateSearch(job){
  if(job!==searchJob)return;
  const count=state.hits.length;
  state.hitIndex=state.hits.indexOf(job.selected);
  job.heading.textContent=(count===maxSearchHits?'先頭の ':state.hitIndex>=0?(state.hitIndex+1)+' / ':'')+count+' 件';
  if(job.reading)job.progress.textContent='検索 '+job.page+' / '+total();
  else if(!background)job.progress.textContent='';
  job.empty.hidden=!!count;
  if(!count)job.empty.textContent=job.reading?'PDFの文字を検索中…':job.error?'一部のページを検索できませんでした。':
    background&&!background.limit&&background.done.size+background.failed.size<indexTarget(background)?
      (background.paused?'自動OCRを再開すると、残りのページも検索できます。':
       indexDeferred()?'変換・印刷プレビューを離れると、残りのページの認識を再開します。':
       '認識済みのページには一致がありません。新しい結果はここに追加されます。'):
      '一致する文字がありません。';
  if(job.error)job.heading.title=job.error;
  off('prevHit',!count);off('nextHit',!count);
  $('status').textContent=count?(state.hitIndex>=0?(state.hitIndex+1)+' / ':'')+count+' 件':job.reading?'検索中…':'0 件';
}
function addHits(job,hits){
  if(job!==searchJob||!hits.length||state.hits.length>=maxSearchHits)return;
  const page=hits[0].page;
  // Keep the buttons themselves stable when another page finishes.
  let at=state.hits.findIndex(h=>h.page>page||h.page===page&&h.ocr&&!hits[0].ocr);
  if(at<0)at=state.hits.length;
  const accepted=hits.slice(0,maxSearchHits-state.hits.length);
  const frag=document.createDocumentFragment();
  for(const hit of accepted){
    hit.serial=++matchSequence;
    const b=button('');b.append(el('small','',hit.page+' 頁'));
    if(hit.ocr)b.append(el('span','ocrTag','OCR'));
    const excerpt=el('span','rowText'),label=hit.display;
    const start=hit.markStart??label.indexOf(job.term),end=hit.markEnd??(start+job.term.length);
    if(start>=0&&end>start)excerpt.append(label.slice(0,start),el('mark','',label.slice(start,end)),label.slice(end));
    else excerpt.textContent=label;
    b.append(excerpt);
    b.onclick=()=>run(()=>showHit(state.hits.indexOf(hit)));frag.append(b);
  }
  state.hits.splice(at,0,...accepted);
  job.scroll.insertBefore(frag,job.scroll.children[at]||null);
  updateSearch(job);
  if(job.selected)positionResults();
}
function clearManualSearch(pages,refresh=false){
  const job=searchJob;
  if(!job||!background)return;
  // Retire the exact in-flight request. Manual edits and region changes
  // replace the previous search scope, including on automatic pages.
  const cleared=new Set(),previous=new Map();
  for(const page of pages)if(job.checked.delete(page)||refresh)cleared.add(page);
  if(!cleared.size)return;
  const removed=hit=>hit.ocr&&cleared.has(hit.page);
  // At the cap the scan may have skipped later matches. Refill from the
  // cached index without reopening the popup or jumping out of OCR mode.
  if(state.hits.length===maxSearchHits&&state.hits.some(removed)){
    run(()=>scanSearch(job.term));
    return;
  }
  for(let i=state.hits.length-1;i>=0;i--){
    const hit=state.hits[i];
    if(!removed(hit))continue;
    if(!refresh&&background.automatic.has(hit.page)){
      if(!previous.has(hit.page))previous.set(hit.page,[]);
      previous.get(hit.page).push(hit);
    }
    if(job.selected===hit)job.selected=null;
    if(state.hit===hit)state.hit=null;
    job.scroll.children[i].remove();
    state.hits.splice(i,1);
  }
  updateSearch(job);positionResults();
  // A cleared page may still have a legitimate background index. Requery
  // that cache, since it can have additional hits outside the old scope.
  return Promise.all([...cleared].filter(page=>refresh||background.automatic.has(page))
    .map(page=>extendSearch(page,previous.get(page))));
}
async function extendSearch(page,previous){
  const job=searchJob;
  if(!job||!background||job.checked.has(page)||state.hits.length>=maxSearchHits)return;
  const ocrSearch=searchOCRScope(page);
  const opts={...recognitionOptions(page,model()),ocrSearch};
  // Completed pages normally use only the PDF. A manual review may have
  // found new locations. The worker filters out all native matches.
  if(!ocrSearch.manual&&!ocrSearch.automatic)return;
  // Clearing and re-recognizing can start a second request for the same
  // page before the first reply arrives. Only the latest may publish hits.
  job.checked.set(page,opts);
  try{
    const hits=await request('ocrFind',{...opts,term:job.term});
    if(job!==searchJob||job.checked.get(page)!==opts)return;
    // Keep references for the same match when the automatic search
    // supplies a word box inside what used to be a review-row box.
    if(hits&&previous?.length)for(let i=0;i<hits.length;i++){
      const [l,t,r,b]=hits[i].boxes[0],x=(l+r)/2,y=(t+b)/2;
      const j=previous.findIndex(old=>{
        const [a,c,u,v]=old.boxes[0];
        return a<=x&&x<=u&&c<=y&&y<=v;
      });
      if(j>=0)hits[i]=Object.assign(previous.splice(j,1)[0],hits[i]);
    }
    if(hits)addHits(job,hits);else job.checked.delete(page);
  }catch(e){
    if(job!==searchJob||job.checked.get(page)!==opts)return;
    job.error=e.message;
  }
  updateSearch(job);
}
async function showHit(index){
  const job=searchJob;
  if(!job||!state.hits.length||state.cmd)return;
  const i=(index+state.hits.length)%state.hits.length;
  const hit=state.hits[i];
  job.selected=hit;
  if(state.mode!=='read')await changeMode('read');
  if(job!==searchJob||job.selected!==hit||state.mode!=='read')return;
  await go(hit.page,{},false,hit);
  if(job!==searchJob||job.selected!==hit||state.page!==hit.page)return;
  const target=layer()?.querySelector('.hit');
  if(target){
    const v=$('viewport').getBoundingClientRect(),r=target.getBoundingClientRect();
    if(r.top<v.top||r.bottom>v.bottom||r.left<v.left||r.right>v.right){
      state.x+=v.left+v.width/2-r.left;state.y+=v.top+v.height/2-r.top;scaleStage();
    }
  }
  markSearchRow(job);
}
function markSearchRow(job){
  updateSearch(job);positionResults();
  job.scroll.querySelector('.on')?.classList.remove('on');
  const row=job.scroll.children[state.hitIndex];
  row?.classList.add('on');
  if(!$('results').hidden)row?.scrollIntoView({block:'nearest'});
}
async function search(dir=1){
  const term=$('query').value.trim();
  if(!usable()||!state.doc.extract)return;
  if(!term){$('query').focus();return}
  if(term===state.term&&searchJob){
    showResults(true);positionResults();
    if(state.hits.length)return showHit(state.hitIndex<0?(dir<0?-1:0):state.hitIndex+dir);
    return;
  }
  return scanSearch(term,dir);
}
async function scanSearch(term,dir=0){
  const show=dir!==0||!$('results').hidden;
  resetSearch();
  state.term=term;
  const job=searchJob={term,reading:true,selected:null,error:'',checked:new Map(),page:0,
    scan:++scanSequence,batch:new Map(),parallel:!state.doc.protected&&total()>=48&&state.doc.bytes<=96*1024*1024};
  const startPage=state.page,startMode=state.mode,rev=state.doc.rev;
  const canJump=()=>dir!==0&&!job.selected&&state.hits.length&&!$('results').hidden&&state.page===startPage&&state.mode===startMode&&usable()&&!state.cmd;
  const key=foldSearch(term);
  searchPanel(job,show);
  job.yieldAt=performance.now()+10;
  try{
    for(let page=1;page<=total();page++){
      if(job!==searchJob||state.hits.length>=maxSearchHits)break;
      while(job===searchJob&&(!active()||state.cmd)){
        if(active())await sleep(50);
        else await new Promise(resolve=>{tab.wake=resolve});
      }
      if(job!==searchJob)return;
      job.page=page;
      try{
        const entry=await searchableText(job,page);
        if(job!==searchJob)return;
        // Keep the cached negative fast path. For candidate pages share
        // the native offset calculation with MCP. Protected text stays local.
        const hits=!key||!entry.folded.includes(key)?[]:state.doc.protected?findRange(entry,key):
          await request('searchHits',{page,text:entry.text,term,limit:maxSearchHits-state.hits.length});
        if(job!==searchJob)return;
        addHits(job,hits.map(hit=>({...hit,page})));
        if(background?.automatic.has(page)||!ocr.applied&&ocr.pages.has(page))await extendSearch(page);
        if(job!==searchJob)return;
        // A forward search can show the first match while later pages load.
        if(dir>0&&hits.length&&startMode==='read'&&canJump())await showHit(0);
      }catch(e){
        if(job!==searchJob)return;
        job.error=e.message;
      }
      if(job!==searchJob)return;
      // Yield by time, not page count. Thousands of short cached pages
      // should not each incur a separate browser timer.
      if(page%8===0&&performance.now()>=job.yieldAt){
        job.progress.textContent='検索 '+page+' / '+total();
        await sleep(0);job.yieldAt=performance.now()+10;
      }
    }
  }finally{
    job.batch.clear();
    if(job.started)await native('endSearch',{rev,scan:job.scan}).catch(()=>{});
  }
  if(job!==searchJob)return;
  job.reading=false;paintIndex();updateSearch(job);
  if(canJump())await showHit(dir<0?-1:0);
}
const copy=async text=>{
  if(!state.doc?.extract||(state.doc.protected&&state.mode==='ocr'))return;
  if(!text?.trim())return toast('コピーする文字がありません。');
  await request('copy',{text});toast('コピーしました。',1600);
};
Object.assign(actions,{
  open:()=>openDoc(),save:saveAs,closeFile:e=>closeDoc('close',e?.tab||tab),quit:()=>closeDoc('quit'),
  minimize:()=>native('minimize'),maximize:()=>native('maximize'),
  home:()=>{state.home=true;state.frame++;closeMenu();showResults(false);toast('');title()},
  resume:()=>{
    if(!state.doc)return;
    state.home=false;layout();pumpThumbs();
    if(state.mode==='print'&&!printPlan&&!printUncommitted)return replan();
    return render();
  },
  menu:()=>popup('menu',$('menuButton')),options:e=>popup('options',e?.target?.closest('button')||findButton('options')),
  help:()=>promptUser('操作ガイド',$('guide').content.cloneNode(true),['閉じる']),
  about:async()=>{
    const {product,original,copyright,version,engine}=state.settings;
    const info=el('div','aboutInfo');
    const owner=el('div','aboutOwner');
    owner.append(el('span','licenseTag','MIT License'),el('span','',copyright));
    if(product!==original)owner.append(el('span','derivedFrom',original+' の派生版'));
    const tech=el('table','aboutTech');
    tech.append(el('caption','','使用技術・ライセンス'));
    for(const [name,role,detail] of [
      ['PDFium','PDF表示・編集','BSD 3-Clause License'],
      ['PaddleOCR','AI文字認識・向き判定','PP-OCRv6 small / PP-LCNet'],
      ['mixed-v1','伝票・取説向けの追加学習','PP-OCRv6 small / 日英 / INT8'],
      ['Darkline','OCR処理','reader-ocr'],
      ['RTen','AI推論エンジン','ONNX'],
      ['WebView2','ユーザーインターフェース','Microsoft'],
      ['Rust','アプリケーション基盤','標準ライブラリ・依存クレート']
    ]){
      const row=tech.insertRow(),label=el('th','',name);
      label.scope='row';
      row.append(label,el('td','',role),el('td','',detail));
    }
    info.append(owner,el('div','aboutEngine',engine),tech,
      el('div','aboutCredits','Copyright 2014 The PDFium Authors\nCopyright (c) PaddlePaddle Authors. All rights reserved.'),
      el('div','aboutLocal','PDF と OCR はこの PC の AppContainer 内で処理します。PDF は別名で保存します。'));
    const choices=['閉じる','ライセンス全文を表示'];
    if(product===original){
      choices.splice(1,0,'アップデートを確認');
      info.append(el('div','aboutLocal','「アップデートを確認」で既定のブラウザーに GitHub の最新リリースを開きます。'));
    }
    const r=await promptUser(product+'　v'+version,info,choices);
    if(r===1&&product===original){
      const {url,opened}=await native('openLatestRelease');
      const fallback=el('div','',opened
        ?'ブラウザーに表示されない場合は、次の URL をコピーして開いてください。'
        :'既定のブラウザーを開けませんでした。次の URL をコピーして開いてください。');
      const field=el('textarea','releaseUrl');field.rows=2;
      field.readOnly=true;field.value=url;
      field.setAttribute('aria-label','最新リリースの URL');
      field.onfocus=field.onclick=()=>field.select();
      fallback.append(field);
      const dialog=promptUser('GitHub の最新リリース',fallback,['閉じる']);
      field.focus();
      return dialog;
    }
    if(r!==choices.length-1)return;
    const texts=await native('notices');
    const panel=el('div','licensePanel'),picker=el('div','even'),content=el('div','licenseText');
    picker.setAttribute('role','group');picker.setAttribute('aria-label','ライセンスの種類');
    content.tabIndex=0;content.setAttribute('role','region');
    const labels=['アプリ本体','OCRモデル','ライブラリ'];
    function showLicense(index){
      Array.from(picker.children).forEach((b,i)=>{
        b.classList.toggle('on',i===index);
        b.setAttribute('aria-pressed',String(i===index));
      });
      content.setAttribute('aria-label',labels[index]);
      content.textContent=texts[index];content.scrollTop=0;
    }
    labels.forEach((label,i)=>{
      const choice=button('',label);
      choice.onclick=()=>showLicense(i);
      picker.append(choice);
    });
    panel.append(picker,content);showLicense(0);
    await promptUser('ライセンス',panel,['閉じる'],true);
    panel.remove();
  },
  theme:()=>document.documentElement.classList.toggle('dark'),
  thumbs:()=>{state.rail=!state.rail;layout();return render()},
  drawer:toggleDrawer,
  hand:()=>{if(!state.doc.extract)return toast('この PDF の文字はコピーできません。');state.hand=!state.hand;layout();return render()},
  book:()=>{state.book=!state.book;resetView();layout();return render()},
  cover:()=>{state.cover=!state.cover;layout();return render()},
  rtl:()=>{state.rtl=!state.rtl;layout();return render()},
  resetView:clearAll,fit:()=>fit(state.fit==='width'?'page':'width'),fitWidth:()=>fit('width'),fitPage:()=>fit('page'),
  actual:()=>fit('manual'),zoomIn:()=>zoom(1.2),zoomOut:()=>zoom(1/1.2),
  quickZoom:()=>popup('zoom',findButton('quickZoom')),
  zoomPreset:e=>zoom(Number(e.target.closest('button').dataset.percent)/100/state.zoom),
  prev:e=>go(step(-1),{key:e?.key}),next:e=>go(step(1),{key:e?.key}),
  viewBack:()=>visit(-1),viewForward:()=>visit(1),
  gridSize:e=>resizeGrid(Number(e.target.closest('button').dataset.size)),
  turn:()=>rotatePreview(false),
  auto:()=>rotatePreview(true),
  undo:()=>mutate('undo'),redo:()=>mutate('redo'),
  find:()=>{if(!state.doc?.extract)return;$('query').focus();$('query').select();if(searchJob){showResults(true);positionResults()}},
  search:()=>search(),prevHit:()=>showHit(state.hitIndex<0?-1:state.hitIndex-1),nextHit:()=>showHit(state.hitIndex+1),
  clearQuery:()=>{$('query').value='';resetSearch();$('query').focus()},
  closeSearch:resetSearch,cancel:cancelTask
});
for(const key of Object.keys(labels))actions[key]=()=>changeMode(key);
function dispatch(name,event){
  if(!active()||!actions[name])return;
  if(name==='stopAI')return run(actions.stopAI);
  if(tab.bridgeBusy&&!['minimize','maximize'].includes(name))return toast('AI 連携の処理中です。');
  if(dropping&&!['maximize','minimize','cancel'].includes(name))return toast('PDF を開いています。');
  const closingPrint=name==='closeFile'&&(!event?.tab||event.tab===tab)&&state.cmd?.print&&state.doc?.printOnly;
  if(state.cmd&&!closingPrint&&!['quit','maximize','minimize','cancel'].includes(name)){toast('処理の完了をお待ちください。');return}
  if($('dialog').open)return;
  return run(()=>actions[name](event));
}
let dragging,space=false,ignoreClick=false;
function documentPoint(e,n=state.page){
  const node=layer(n).parentElement;
  const r=node.getBoundingClientRect();
  let x=(e.clientX-r.left)/r.width,y=(e.clientY-r.top)/r.height;
  switch(visibleAngle(n)){
    case 90:[x,y]=[y,1-x];break;
    case 180:x=1-x;y=1-y;break;
    case 270:[x,y]=[1-y,x];break;
  }
  const [w,h]=points(n);
  return [clamp(x*w,0,w),clamp(y*h,0,h)];
}
function bindPointer(){
  $('grip').onpointerdown=e=>{
    if(e.button!==0)return;
    const key=drawerKey();
    dragging={kind:'pane',key};$('grip').setPointerCapture(e.pointerId);
  };
  $('grip').ondblclick=()=>{delete state.widths[drawerKey()];layout();run(render)};
  $('viewport').onpointerdown=e=>{
    if(e.button!==0||e.target.closest('button:not(.pdfLink),#floatBar')||state.cmd)return;
    if(!state.hand&&!space&&state.mode==='read')return;
    if(state.mode==='ocr'&&ocr.selecting&&!space&&layer()?.contains(e.target)){
      ocr.box=null;
      dragging={kind:'ocr',x:e.clientX,y:e.clientY,start:documentPoint(e)};
      return;
    }
    const action=space?null:editGesture(e);
    dragging={kind:action?'edit':'pan',x:e.clientX,y:e.clientY,dx:state.x,dy:state.y,action};
    // Capture only once the pointer moves. A stationary press must still
    // reach the clicked OCR row or PDF object.
  };
  listen(window,'pointermove',e=>{
    if(!dragging||!(e.buttons&1))return;
    const d=dragging;
    if(d.kind==='pane'){state.widths[d.key]=innerWidth-e.clientX;layout();scheduleRender(60);return}
    if(!d.moved&&Math.hypot(e.clientX-d.x,e.clientY-d.y)<4)return;
    if(!d.moved){d.moved=true;$('viewport').setPointerCapture(e.pointerId)}
    if(d.kind==='ocr'){
      if(ocr.selecting&&layer())moveOCRRegion(d.start,documentPoint(e));
      return;
    }
    if(d.kind==='edit'){dragEdit(d.action,documentPoint(e));return}
    $('viewport').classList.add('dragging');
    state.x=d.dx+e.clientX-d.x;state.y=d.dy+e.clientY-d.y;
    scaleStage();
  });
  function end(e){
    if(!dragging)return;
    const pick=dragging.kind==='ocr'&&ocr.selecting;
    const region=dragging.kind==='edit'&&manualRegion();
    if((pick||region)&&e?.type==='pointerup'&&layer()&&Math.hypot(e.clientX-dragging.x,e.clientY-dragging.y)>=4){
      dragging.moved=true;
      if(pick)moveOCRRegion(dragging.start,documentPoint(e));
      else dragEdit(dragging.action,documentPoint(e));
    }
    if(dragging.kind==='pane')scheduleRender(5);
    if(dragging.moved){ignoreClick=true;setTimeout(()=>{ignoreClick=false},0)}
    dragging=null;$('viewport').classList.remove('dragging');
    if(pick){
      if(e?.type==='pointerup'&&state.mode==='ocr'&&!state.cmd)run(finishOCRRegion);
      else selectOCRRegion(false);
    }
  }
  listen(window,'pointerup',end);listen(window,'pointercancel',end);
  listen(window,'blur',()=>{space=false;end()});
}
let renderTimer;
function scheduleRender(delay=85){clearTimeout(renderTimer);renderTimer=setTimeout(()=>run(render),delay)}
async function jumpToPage(){
  const field=$('pageNo'),value=field.value.normalize('NFKC').trim(),n=Number(value);
  if(!usable())return;
  if(!/^\d+$/.test(value)||n<1||n>total()){
    field.value=state.page;
    return toast('ページ番号は 1～'+total()+' の数字で入力してください。');
  }
  try{if(n!==state.page)await go(n)}
  finally{if(document.activeElement!==field)field.value=state.page}
}
function bind(){
  closeMenu();showResults(false);
  $('pageNo').title='ページ番号を入力して Enter で移動　Ctrl+G';
  $('pageNo').setAttribute('aria-keyshortcuts','Control+G');
  listen(document,'pointerdown',e=>{
    if(!e.target.closest('#menu,#menuButton')&&!menuOrigin?.contains(e.target))closeMenu();
    if(!e.target.closest('#searchBox,#results'))showResults(false);
    if(e.target.closest('#rail'))focusZone('rail');
    if(e.target.closest('#drawer'))focusZone('drawer');
    if(e.target.closest('#work,#strip'))focusZone('work');
  });
  listen(document,'click',e=>{
    if(ignoreClick||e.target.closest('dialog'))return;
    const target=e.target.closest('[data-act]');
    const thumb=e.target.closest('.thumb');
    if(thumb)return run(()=>go(Number(thumb.dataset.page),e));
    if(target&&!target.disabled){
      const name=target.dataset.act;
      if(target===menuOrigin&&!$('menu').hidden){closeMenu(true);return}
      closeMenu(!!target.closest('#menu'));
      const cell=target.closest('.cell');
      if(cell){
        const n=Number(cell.dataset.n);
        if(!state.pages.has(n))selectPage(n);
        layout();
      }
      dispatch(name,e);
    }
  });
  listen(document,'contextmenu',e=>{
    e.preventDefault();
    if(e.target.closest('[data-act="actual"]'))popup('options',findButton('actual'));
    if(e.target.closest('[data-act="turn"]')){if(state.angles.delete(state.page))indexSettingsChanged();run(render)}
  });
  $('query').onkeydown=e=>{
    if(e.isComposing||e.keyCode===229||e.ctrlKey||e.altKey)return;
    if(e.key==='Enter'||['ArrowUp','ArrowDown'].includes(e.key)&&searchJob){
      e.preventDefault();run(()=>search(e.shiftKey||e.key==='ArrowUp'?-1:1));
    }
  };
  $('query').oninput=resetSearch;
  $('grid').ondblclick=e=>{
    const thumb=e.target.closest('.thumb');
    if(thumb&&+thumb.dataset.page===state.page&&!e.ctrlKey&&!e.shiftKey)dispatch('read');
  };
  $('pageNo').onkeydown=e=>{
    if(e.isComposing||e.keyCode===229||!['Enter','Escape'].includes(e.key))return;
    e.preventDefault();
    if(e.key==='Escape')$('pageNo').value=state.page;
    $('pageNo').blur();
    ($('viewport').hidden?$('gridView').querySelector('button'):$('viewport')).focus();
  };
  $('pageNo').onchange=()=>run(jumpToPage);
  $('pageNo').onfocus=()=>$('pageNo').select();
  listen(document,'keydown',keys);
  listen(document,'keyup',e=>{if(e.code==='Space')space=false});
  bindPointer();bindDrops();
  let wheelAt=0;
  $('desk').addEventListener('wheel',e=>{
    if(state.cmd||e.target.closest('select,textarea,input')||state.mode==='print')return;
    const dir=Math.sign(e.deltaY);
    if(!dir)return;
    if(e.target.closest('#drawer')){
      if(state.mode==='ocr'&&e.target.closest('#ocrTable')&&ocrRows().length){
        e.preventDefault();if(performance.now()-wheelAt>85){wheelAt=performance.now();run(()=>nextLine(dir))}
      }
      return;
    }
    // The lists scroll independently. Hovering over one must never change
    // the document scale, even when the last click was on the page.
    if(e.target.closest('#rail,#gridView'))return;
    e.preventDefault();
    const r=$('viewport').getBoundingClientRect();
    run(()=>zoom(dir>0?1/1.13:1.13,e.clientX-r.left-r.width/2,e.clientY-r.top-r.height/2,true));
  },{passive:false});
  listen(window,'resize',()=>{if(usable()){layout();positionResults();scheduleRender()}});
}

function bindDrops(){
  let moving=null;
  $('grid').addEventListener('dragstart',e=>{
    const t=e.target.closest('.thumb');
    if(!t||state.cmd)return e.preventDefault();
    moving=Number(t.dataset.page);
    e.dataTransfer.setData('text/plain',String(moving));e.dataTransfer.effectAllowed='move';
  });
  listen(document,'dragover',e=>{
    e.preventDefault();
    if(moving){
      const cell=e.target.closest('.cell');
      for(const item of all('.cell.drop'))item.classList.remove('drop');
      if(cell){cell.classList.add('drop');e.dataTransfer.dropEffect='move'}
    }else if(Array.from(e.dataTransfer.types).includes('Files')&&!state.cmd&&!dropping&&!$('dialog').open){
      e.dataTransfer.dropEffect='copy';$('drag').hidden=false;
    }
  });
  listen(document,'dragleave',e=>{if(!e.relatedTarget)$('drag').hidden=true});
  listen(document,'drop',e=>{
    e.preventDefault();$('drag').hidden=true;
    if(moving){
      const dest=Number(e.target.closest('.cell')?.dataset.n);
      if(dest&&dest!==moving){selectPage(moving);run(()=>movePages(dest))}
      moving=null;
    }else if(e.dataTransfer.files.length&&!state.cmd){
      const files=Array.from(e.dataTransfer.files);
      run(()=>dropFiles(files));
    }
  });
  listen(document,'dragend',()=>{moving=null;for(const item of all('.cell.drop'))item.classList.remove('drop')});
}
function keys(e){
  if(e.defaultPrevented||e.isComposing||e.keyCode===229||$('dialog').open)return;
  const input=e.target.closest('input,textarea,select');
  const k=e.key.toLowerCase();
  if(e.target.closest('#ocrReviewLine')&&['arrowleft','arrowright'].includes(k))return;
  if(!$('menu').hidden){
    if(k==='escape'||k==='f10'){e.preventDefault();closeMenu(true);return}
    if(['arrowup','arrowdown','home','end'].includes(k)){
      e.preventDefault();
      const choices=all('button:enabled',$('menu')),i=choices.indexOf(document.activeElement);
      choices[k==='home'?0:k==='end'?choices.length-1:(i+(k==='arrowup'?-1:1)+choices.length)%choices.length]?.focus();
      return;
    }
    if(k==='tab'||e.ctrlKey)closeMenu(true);
    else return;
  }
  if(k==='escape'){
    if(state.cmd)return cancelTask();
    if(printOnly()&&state.mode==='print')return dispatch('discardJob');
    if(!$('results').hidden||state.hit){
      if(e.target.closest('#results'))$('query').focus();
      return dispatch('closeSearch');
    }
    if(ocr.selecting){selectOCRRegion(false);return}
    if(usable()&&manualRegion()){
      if(dragging?.kind==='edit')dragging=null;
      e.preventDefault();return dispatch('drawFigure');
    }
    if(state.home&&state.doc)return dispatch('resume');
    if(usable())dispatch('read');return;
  }
  if(k==='f10'&&!e.shiftKey){e.preventDefault();dispatch('menu');return}
  if(k==='f1'){e.preventDefault();dispatch('help');return}
  if(!input&&e.code==='Space'&&!e.target.closest('button')){space=true;e.preventDefault();return}
  if(e.ctrlKey&&k==='o'){e.preventDefault();dispatch('open');return}
  if(e.ctrlKey&&k==='tab'){e.preventDefault();stepTab(e.shiftKey?-1:1,true);return}
  if(e.ctrlKey&&k==='w'&&state.doc){e.preventDefault();dispatch('closeFile');return}
  if(!usable())return;
  if(e.altKey&&!e.ctrlKey&&!e.shiftKey&&['arrowleft','arrowright'].includes(k)&&
    (!input||input===$('query'))&&state.mode!=='print'){
    e.preventDefault();dispatch(k==='arrowleft'?'viewBack':'viewForward');return;
  }
  if(k==='enter'&&!e.ctrlKey&&!e.altKey&&e.target.closest('#grid .thumb.current')){
    e.preventDefault();dispatch('read');return;
  }
  if(e.ctrlKey&&k==='g'&&!state.cmd&&!$('strip').hidden){
    e.preventDefault();$('pageNo').focus();$('pageNo').select();return;
  }
  if(k==='f3'&&!e.ctrlKey){
    e.preventDefault();run(()=>search(e.shiftKey?-1:1));return;
  }
  const list=e.target.closest('#thumbs,#grid');
  if(!input&&!e.ctrlKey&&!e.altKey&&list&&['arrowup','arrowdown','arrowleft','arrowright','home','end'].includes(k)){
    const columns=list.id==='grid'?getComputedStyle(list).gridTemplateColumns.split(' ').length:1;
    const n=({arrowup:state.page-columns,arrowdown:state.page+columns,arrowleft:state.page-1,
      arrowright:state.page+1,home:1,end:total()})[k];
    const origin=document.activeElement;
    e.preventDefault();run(async()=>{
      await go(n,e);
      if(document.activeElement===origin||!origin.isConnected&&document.activeElement===document.body)
        list.querySelector('.current')?.focus({preventScroll:true});
    });return;
  }
  if(!input&&['home','end'].includes(k)&&state.mode!=='print'){
    e.preventDefault();run(()=>go(k==='home'?1:total()));return;
  }
  if(e.ctrlKey&&k==='c'&&!input){
    if(state.doc.protected&&state.mode==='ocr'){e.preventDefault();return}
    const selected=window.getSelection().toString();
    if(selected){e.preventDefault();run(()=>copy(selected));return}
    if(['ocr','text','image'].includes(state.mode)){dispatch(state.mode==='ocr'?'copyLine':'copyObj');e.preventDefault()}
    return;
  }
  if(input&&e.ctrlKey&&['z','y','a'].includes(k))return;
  if(e.ctrlKey&&k==='enter'&&e.target.closest('#query,#pageNo'))return;
  let act;
  if(e.ctrlKey){
    act=({s:'save',p:'print',z:'undo',y:'redo',f:'find',r:'replaceMode','0':'fitPage','1':'actual','2':'fitWidth','+':'zoomIn','=':'zoomIn','-':'zoomOut',enter:'applyMode'})[k];
    if(e.shiftKey&&k==='e')act='convert';
  }else if(k==='f4')act='thumbs';
  else if(!input)act=({f2:'text',pageup:state.mode==='print'?'prevFace':'prev',pagedown:state.mode==='print'?'nextFace':'next',arrowleft:state.rtl?'next':'prev',arrowright:state.rtl?'prev':'next'})[k];
  if(act){e.preventDefault();if(!findButton(act)?.disabled)dispatch(act,e)}
}
actions.applyMode=()=>{
  const name=({ocr:'applyOCR',text:edit.action==='replaceAll'?'replaceAll':'applyObj',image:'applyObj',convert:'writeExport'})[state.mode];
  if(!name)return;
  const target=$(state.mode).querySelector('button[data-act="'+name+'"]');
  if(target&&!target.disabled&&target.offsetWidth)dispatch(name);
};
function prepare(settings){
  state.settings=settings;
  for(const [key,glyph]of Object.entries({read:'view',text:'text',image:'image',ocr:'ocr',pages:'pages',convert:'convert'})){
    const b=button(key,labels[key],glyph,'mode');b.title=labels[key];$('modes').append(b);
  }
  initOCR();initEdit();initExport();icons();icons(header);bind();title();
}
async function start(){
  state.settings=await native('ready');
  if(state.settings.startup)await run(()=>openDoc('startup'));
  if(typeof runChecks==='function')await runChecks();
}
Object.assign(tab,{state,prepare,start,run,dispatch,busy,busyInfo,icons,toast,promptUser,openDoc,saveDocument,
  native:(...args)=>native(...args),loadDocument,unsaved,clearDocument,suspend,resumeView});
