// One WebView and one set of native reply IDs for the whole window. Editor
// state, pending input and the native document session belong to a single tab.
const pending=new Map(),openTabs=[];
let nextRequest=0,nextTab=0,activeTab=null,dropping=false;
let guiShare=null;
const header=document.getElementById('title'),tabList=document.getElementById('docTabs');
const tabRegion=document.getElementById('tabRegion');
const backTab=document.getElementById('tabsBack'),forwardTab=document.getElementById('tabsForward');
const emptyEditor=document.getElementById('editor').cloneNode(true);
chrome.webview.addEventListener('message',({data:m})=>{
  if(m.event==='bridgeCall'){
    if(guiShare?.grant===m.grant&&guiShare.tab.id===m.tab)guiShare.tab.bridgeCall(m);
    return;
  }
  if(m.event==='bridgeEnd'){
    if(guiShare?.grant===m.grant)guiShare.tab.forgetBridge();
    return;
  }
  if(m.event==='close')return activeTab?.dispatch('quit');
  if(m.event==='progress'){
    if(activeTab?.state.cmd?.inspection?.id===m.tab)activeTab.busyInfo('詳細検査中　'+m.done+' / '+m.total+' ページ');
    else if(m.tab===activeTab?.id)activeTab.busyInfo('印刷中　'+m.done+' / '+m.total+' 面');
    return;
  }
  const slot=pending.get(m.id);
  if(!slot)return;
  pending.delete(m.id);
  if(m.error)slot.reject(new Error(m.error));else slot.resolve(m.value);
});

function makeTab(root=emptyEditor.cloneNode(true)){
  const tab={id:++nextTab,root,bindings:[],scroll:[]};
  createEditor(tab);
  return tab;
}
// Keep just the active view in the document so that IDs, access keys, labels
// and window-level event handlers always refer to the visible PDF.
function mountTab(tab){
  const old=activeTab;
  if(old){
    old.events.abort();
    old.suspend();
    old.root.replaceWith(tab.root);
  }
  activeTab=tab;
  if(!tab.events)tab.prepare(old?.state.settings);
  tab.events=new AbortController();
  for(const bind of tab.bindings)bind(tab.events.signal);
}
function showTab(tab,keyboard=false){
  if(!tab||activeTab.state.cmd||activeTab.bridgeBusy||dropping||document.querySelector('dialog[open]'))return;
  if(tab===activeTab&&!tab.state.home)return;
  if(tab!==activeTab)mountTab(tab);
  const result=tab.run(tab.resumeView);
  if(keyboard)tab.select.focus({preventScroll:true});
  return result;
}
function stepTab(by,keyboard=false){
  if(openTabs.length<2)return;
  return showTab(openTabs[(openTabs.indexOf(activeTab)+openTabs.length+by)%openTabs.length],keyboard);
}
function createTabButton(tab){
  const node=document.createElement('div');node.className='docTab';
  const select=document.createElement('button');select.setAttribute('role','tab');
  select.id='doc-tab-'+tab.id;
  select.innerHTML='<span data-i="file"></span><span class="dirty" hidden></span><span class="fileName"></span>';
  const close=document.createElement('button');close.className='tabClose';close.dataset.i='x';
  node.append(select,close);tab.icons(node);
  select.onclick=()=>showTab(tab);
  close.onclick=()=>activeTab.dispatch('closeFile',{tab});
  node.onauxclick=e=>{if(e.button===1){e.preventDefault();close.click()}};
  select.onkeydown=e=>{
    if(e.ctrlKey||e.altKey||e.isComposing)return;
    if(!['ArrowLeft','ArrowRight','Home','End','Delete'].includes(e.key))return;
    e.preventDefault();e.stopPropagation();
    if(e.key==='Delete')close.click();
    else if(e.key==='Home'||e.key==='End')showTab(openTabs.at(e.key==='Home'?0:-1),true);
    else stepTab(e.key==='ArrowLeft'?-1:1,true);
  };
  Object.assign(tab,{node,select,close});
  tabList.append(node);
}
function updateTabLabel(tab){
  if(!tab.node||!tab.state.doc)return;
  const {select,close,state}=tab;
  const file=state.doc.file,dirty=tab.unsaved();
  if(tab.file===file&&tab.dirty===dirty)return;
  tab.file=file;tab.dirty=dirty;
  select.querySelector('.fileName').textContent=file;
  select.querySelector('.dirty').hidden=!dirty;
  select.title=file+(dirty?'　未保存の変更':'');
  select.setAttribute('aria-label',select.title);
  close.title=file+' を閉じる';
  close.setAttribute('aria-label',close.title);
}
function syncTabs(){
  const doc=activeTab.state.doc,home=activeTab.state.home;
  tabRegion.hidden=!doc;
  if(!doc)return;
  const fresh=!activeTab.node;
  if(fresh)createTabButton(activeTab);
  updateTabLabel(activeTab);
  // Zooming and navigating also call title(). Avoid measuring the strip
  // or walking the OCR drafts of inactive tabs on every frame.
  const key=[activeTab.id,home,openTabs.length].join('/');
  if(!fresh&&tabList.dataset.selection===key)return;
  tabList.dataset.selection=key;
  for(const tab of openTabs){
    const {node,select,close}=tab;
    const current=tab===activeTab;
    node.classList.toggle('current',current&&!home);
    select.setAttribute('aria-selected',current&&!home);
    select.tabIndex=current?0:-1;close.tabIndex=current?0:-1;
    if(current)close.setAttribute('aria-keyshortcuts','Control+W');
    else close.removeAttribute('aria-keyshortcuts');
  }
  revealTab();
}
function tabArrows(){
  backTab.disabled=tabList.scrollLeft<1;
  forwardTab.disabled=tabList.scrollLeft+tabList.clientWidth>=tabList.scrollWidth-1;
}
function revealTab(){
  if(tabRegion.hidden)return;
  const overflow=tabList.scrollWidth>tabRegion.clientWidth+1;
  backTab.hidden=forwardTab.hidden=!overflow;
  const item=activeTab.node.getBoundingClientRect(),area=tabList.getBoundingClientRect();
  if(item.left<area.left)tabList.scrollLeft+=item.left-area.left;
  else if(item.right>area.right)tabList.scrollLeft+=item.right-area.right;
  tabArrows();
}
tabList.onscroll=tabArrows;
backTab.onclick=()=>tabList.scrollBy(-Math.max(144,tabList.clientWidth*.7),0);
forwardTab.onclick=()=>tabList.scrollBy(Math.max(144,tabList.clientWidth*.7),0);
tabRegion.addEventListener('wheel',e=>{
  if(!backTab.hidden){e.preventDefault();tabList.scrollLeft+=e.deltaY||e.deltaX}
},{passive:false});
tabRegion.addEventListener('click',e=>e.stopPropagation());
window.addEventListener('resize',revealTab);

async function dropFiles(files){
  if(dropping||activeTab.state.cmd||activeTab.bridgeBusy||document.querySelector('dialog[open]'))return;
  const pdfs=files.filter(file=>/\.pdf$/i.test(file.name));
  if(!pdfs.length)return activeTab.toast('PDF ファイルをドロップしてください。');
  const errors=[];
  dropping=true;
  try{
    // Pass each original WebView2 File to the host. Never take a path from JS.
    for(const file of pdfs){
      try{await activeTab.openDoc('drop',[file])}
      catch(e){errors.push(file.name+'　'+e.message)}
    }
  }finally{dropping=false}
  if(errors.length)await activeTab.promptUser('PDF を開けませんでした',errors.join('\n'),['閉じる']);
  else if(pdfs.length<files.length)activeTab.toast('PDF ファイルだけを開きました。');
}
window.addEventListener('DOMContentLoaded',()=>{
  const first=makeTab(document.getElementById('editor'));
  openTabs.push(first);
  mountTab(first);
  first.run(first.start);
});
