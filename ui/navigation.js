// A view is a page and a few numbers, never the page text, an edit or a
// search result. Commit history only after navigation has been accepted.
const priorViews=[],nextViews=[];
function viewPosition(){
  const {page,zoom,fit,x,y,mode}=state;
  return {page,zoom,fit,x,y,mode,book:spread(),match:state.hit?.serial};
}
function recordMove(previous,direction){
  if(previous.page===state.page||state.mode==='print')return;
  const stack=direction<0?nextViews:priorViews;
  stack.push(previous);
  if(stack.length>64)stack.shift();
  if(!direction){nextViews.length=0;return}
  const saved=(direction<0?priorViews:nextViews).pop();
  showResults(false);
  if(saved?.page===state.page&&saved.mode===state.mode&&saved.book===spread()){
    state.zoom=saved.zoom;state.fit=saved.fit;
    state.x=saved.x;state.y=saved.y;updateFitButton();
    // An OCR hit may have been inserted ahead of this one. Only restore
    // a highlight that still belongs to the current search.
    if(saved.match&&searchJob){
      const hit=state.hits.find(h=>h.serial===saved.match);
      if(hit){
        state.hit=searchJob.selected=hit;
        markSearchRow(searchJob);
      }
    }
  }
}
function visit(direction){
  if(!usable()||state.mode==='print')return;
  const stack=direction<0?priorViews:nextViews;
  while(stack.at(-1)?.page===state.page)stack.pop();
  if(stack.length)return go(stack.at(-1).page,{},false,null,direction);
  updateTrail();
}
function updateTrail(){
  $('viewTrail').hidden=state.mode==='print';
  for(const [button,stack] of [['viewBack',priorViews],['viewForward',nextViews]]){
    const b=findButton(button),n=stack.at(-1)?.page;
    b.disabled=!n;
    const label=button==='viewBack'?'前の表示に戻る':'次の表示に進む';
    b.title=label+(n?'　'+n+' ページ':'')+(button==='viewBack'?'  Alt+←':'  Alt+→');
  }
}

// Each tab owns its display and thumbnail caches. Small previews have a
// separate LRU so zooming through the document doesn't evict the entire grid.
const images=new Map(),reads=new Map(),thumbnails=new Map();
let imageBytes=0,thumbBytes=0,displayRead=null;
// Only immutable native results are shared. The selected object, its draft,
// and the DOM stay with the active view. Nested lists have their own budget.
const pageDetails=new Map(),pendingDetails=new Map();
let detailUnits=0;
function cachedDetail(key){
  const cached=pageDetails.get(key);
  if(!cached)return pendingDetails.get(key);
  pageDetails.delete(key);pageDetails.set(key,cached);
  return Promise.resolve(cached.value);
}
function pageData(op,options){
  if(state.doc.protected||!state.doc.extract)return request(op,options);
  const {page,detail,selection}=options;
  const keyFor=select=>[state.epoch,page,op,detail===false,select].join(':');
  const key=keyFor(!!selection);
  const cached=cachedDetail(key);
  if(cached)return cached;
  if(op==='content'&&selection){
    // The editor already has every character rectangle for this page.
    const full=cachedDetail(keyFor(false));
    if(full)return full.then(({text,boxes})=>({text,boxes,objects:[]}));
  }
  const epoch=state.epoch;
  const task=request(op,options).then(value=>{
    if(epoch!==state.epoch)return value;
    let units=1+(value.length||0)+(value.boxes?.length||0)+
      3*(value.objects?.length||0)+Math.ceil((value.text?.length||0)/32);
    if(value.objects&&units<=12000){
      for(const item of value.objects)units+=Math.ceil((item.text?.length||0)/32);
    }
    if(units<=12000){
      pageDetails.set(key,{value,units});detailUnits+=units;
      while(pageDetails.size>16||detailUnits>24000){
        const first=pageDetails.keys().next().value;
        detailUnits-=pageDetails.get(first).units;pageDetails.delete(first);
      }
    }
    return value;
  }).finally(()=>pendingDetails.delete(key));
  pendingDetails.set(key,task);
  return task;
}
const THUMB_EDGE=192;
const thumbQueue=new Set(),visibleThumbs=new Map(),thumbLists=[];
let thumbBusy=false,thumbTimer=0;
// Page numbers can change after an edit. Keep a compact map to the original
// thumbnail keys for each undo revision, never a second copy of the pixels.
const thumbHistory=new Map();
let thumbIds=new Uint32Array(),nextThumbId=0;
function editedIds({action,pages,at},count){
  const selected=new Set(pages);
  let ids=Array.from(thumbIds);
  switch(action){
    case 'move':
    case 'delete':
      ids=ids.filter((_,i)=>!selected.has(i+1));
      if(action==='move')ids.splice(at-1,0,...pages.map(n=>thumbIds[n-1]));
      break;
    case 'insert':
    case 'blank':
    case 'appendImage':
      if(count<=ids.length)return;
      ids.splice(at,0,...Array(count-ids.length).fill(0));
      break;
    case 'rotate':
    case 'crop':
      for(const n of pages)ids[n-1]=0;
      break;
    case 'split':
      ids=ids.flatMap((id,i)=>selected.has(i+1)?[0,0]:[id]);
      break;
    default:return;
  }
  if(ids.length===count)return Uint32Array.from(ids);
}
function resetThumbIds(meta,change){
  if(!change||!meta||meta.protected){
    thumbnails.clear();thumbBytes=0;thumbHistory.clear();nextThumbId=0;
    thumbIds=new Uint32Array();
  }
  if(!meta)return;
  const count=meta.sizes.length;
  let ids=thumbHistory.get(meta.rev);
  if(!ids&&!meta.protected&&change?.op==='pages')ids=editedIds(change.body,count);
  if(ids?.length!==count)ids=new Uint32Array(count);
  for(let i=0;i<count;i++)if(!ids[i])ids[i]=++nextThumbId;
  thumbIds=ids;
  if(!meta.protected){
    thumbHistory.delete(meta.rev);thumbHistory.set(meta.rev,ids);
    if(thumbHistory.size>26)thumbHistory.delete(thumbHistory.keys().next().value);
  }
}
function invalidateImages(meta,change){
  priorViews.length=nextViews.length=0;
  images.clear();imageBytes=0;reads.clear();displayRead=null;
  pageDetails.clear();pendingDetails.clear();detailUnits=0;
  releaseThumbReaders(false);thumbTasks.clear();thumbBusy=false;
  resetThumbIds(meta,change);
  clearTimeout(thumbTimer);thumbTimer=0;
  thumbQueue.clear();visibleThumbs.clear();
  for(const list of thumbLists)list.root.onscroll=null;
  thumbLists.length=0;
}
function trimImages(){
  while(images.size>1&&(images.size>96||imageBytes+thumbBytes>32*1024*1024)){
    const first=images.keys().next().value;
    imageBytes-=images.get(first).length;images.delete(first);
  }
}
function cacheThumb(page,url){
  const id=thumbIds[page-1];
  if(thumbnails.has(id))thumbBytes-=thumbnails.get(id).length;
  thumbnails.delete(id);thumbnails.set(id,url);thumbBytes+=url.length;
  while(thumbnails.size>256||thumbBytes>8*1024*1024){
    const first=thumbnails.keys().next().value;
    thumbBytes-=thumbnails.get(first).length;thumbnails.delete(first);
  }
  trimImages();
}
function rasterKey(page,edge,color){
  const rounded=clamp(Math.ceil(edge/80)*80,160,3600);
  return {tag:[state.epoch,page,rounded,color].join(':'),rounded};
}
async function raster(page,edge,color=true){
  const {tag,rounded}=rasterKey(page,edge,color);
  if(images.has(tag)){
    const value=images.get(tag);images.delete(tag);images.set(tag,value);return value;
  }
  if(reads.has(tag))return reads.get(tag);
  const epoch=state.epoch;
  const task=request('render',{page,edge:rounded,color}).then(url=>{
    if(state.epoch===epoch){
      images.set(tag,url);imageBytes+=url.length;
      trimImages();
    }
    return url;
  }).finally(()=>reads.delete(tag));
  reads.set(tag,task);return task;
}
async function displayRaster(page,edge,color,img,current,placeholder=false){
  let {tag,rounded}=rasterKey(page,edge,color);
  // Shrinking the view or opening a drawer often just needs a smaller
  // display of a frame we have. Print previews keep their exact raster size.
  if(placeholder&&!images.has(tag)&&!reads.has(tag)){
    for(let n=rounded+80;n<=Math.min(3600,rounded*1.6);n+=80){
      const candidate=rasterKey(page,n,color).tag;
      if(images.has(candidate)||reads.has(candidate)){
        tag=candidate;edge=n;break;
      }
    }
  }
  if(placeholder&&!img.hasAttribute('src')&&!images.has(tag)){
    const thumb=thumbnails.get(thumbIds[page-1]);
    if(thumb)img.src=thumb;
  }
  if(img.dataset.raster!==tag){
    // During a burst of wheel or key events a newer frame may already
    // exist by the time the active raster is returned. Recheck before IPC.
    while(displayRead&&!images.has(tag)&&!reads.has(tag)){
      await displayRead.catch(()=>{});
      if(!current())return;
    }
    if(!current())return;
    const task=raster(page,edge,color);
    if(!images.has(tag)&&!displayRead)displayRead=task;
    let url;
    try{url=await task}
    catch(e){if(current())throw e;return}
    finally{
      if(displayRead===task){displayRead=null;setTimeout(pumpThumbs,0)}
    }
    if(!current())return;
    img.src=url;img.dataset.raster=tag;
  }
  if(!img.complete||!img.naturalWidth){
    try{await img.decode()}
    catch{if(current())throw new Error('ページ画像を表示できませんでした。')}
  }
}

// Fill cache hits together, even while the worker is busy drawing another
// page. The rail and grid can share a page, but scroll independently.
function putThumb(t,url){
  const img=new Image();img.alt='';img.src=url;
  t.firstElementChild.replaceChildren(img);
}
function trackThumb(t,visible){
  const n=Number(t.dataset.page);
  if(visible){
    if(!visibleThumbs.has(n))visibleThumbs.set(n,new Set());
    visibleThumbs.get(n).add(t);
    const id=thumbIds[n-1],url=thumbnails.get(id);
    if(url){
      thumbnails.delete(id);thumbnails.set(id,url);
      if(!t.firstElementChild.firstChild)putThumb(t,url);
    }else if(!t.firstElementChild.firstChild&&![...thumbTasks.values()].includes(n))thumbQueue.add(n);
  }else{
    const nodes=visibleThumbs.get(n);
    nodes?.delete(t);
    if(!nodes?.size){visibleThumbs.delete(n);thumbQueue.delete(n)}
  }
}
function scheduleThumbs(scrolling){
  if(scrolling)clearTimeout(thumbTimer);
  else if(thumbTimer||!thumbQueue.size)return;
  else if(state.mode==='pages'&&state.grid){
    // There is no large page to wait for in the organizer. Start its
    // readers before the browser paints the first batch of empty cells.
    queueMicrotask(pumpThumbs);return;
  }
  // Post after this turn's main raster, including the first document open.
  thumbTimer=setTimeout(()=>{thumbTimer=0;pumpThumbs()},scrolling?42:0);
}
// Never share a PDFium document across threads. For a long, unprotected
// catalog the native host can lend readers based on CPU, RAM and grid size.
let readerGroup=null;
const thumbTasks=new Map();
function releaseThumbReaders(notify=true){
  if(!readerGroup)return;
  clearTimeout(readerGroup.idle);
  readerGroup=null;
  if(notify&&state.doc)request('thumbnailReaders',{enable:false}).catch(()=>{});
}
function prepareThumbReaders(){
  if(readerGroup||thumbQueue.size<8||!state.grid||state.mode!=='pages'||state.doc.protected||
     total()<48||state.doc.bytes<8*1024*1024||state.doc.bytes>96*1024*1024)return;
  const group=readerGroup={count:0,failed:new Set(),idle:0};
  request('thumbnailReaders',{enable:true,tiles:thumbQueue.size}).then(count=>{
    if(group!==readerGroup)return;
    group.count=count;pumpThumbs();
  }).catch(()=>{});
}
function pumpThumbs(){
  if(thumbTimer||displayRead||state.cmd||!usable())return;
  if(!thumbQueue.size){
    if(!thumbBusy&&readerGroup&&!readerGroup.idle)
      readerGroup.idle=setTimeout(releaseThumbReaders,3500);
    return;
  }
  prepareThumbReaders();
  if(readerGroup?.idle){clearTimeout(readerGroup.idle);readerGroup.idle=0}
  const count=readerGroup?.count||0,available=count-(readerGroup?.failed.size||0);
  // A main-worker render also occupies the bridge that dispatches tiles
  // to the readers. Once two are available, keep that bridge responsive.
  for(let lane=available<2?-1:0;lane<count&&thumbQueue.size;lane++){
    if(thumbTasks.has(lane)||readerGroup?.failed.has(lane))continue;
    const page=thumbQueue.has(state.page)?state.page:thumbQueue.values().next().value;
    thumbQueue.delete(page);
    thumbTasks.set(lane,page);thumbBusy=true;
    renderThumb(page,lane);
  }
}
async function renderThumb(page,lane){
  const epoch=state.epoch,group=readerGroup;
  try{
    const options={page,edge:THUMB_EDGE,color:true};
    if(lane>=0)options.thumbReader=lane;
    let url=await request('render',options);
    if(epoch!==state.epoch)return;
    if(!url&&lane>=0){
      // Retire just this lane for the burst. Don't hold back other readers
      // or retry a page that is no longer on screen.
      group.failed.add(lane);
      if(!visibleThumbs.has(page))return;
      if(group!==readerGroup||!usable()||state.cmd||displayRead||thumbTimer){
        thumbQueue.add(page);return;
      }
      delete options.thumbReader;
      url=await request('render',options);
      if(epoch!==state.epoch)return;
    }
    if(!url)throw new Error(page+' ページのサムネイルを表示できませんでした。');
    cacheThumb(page,url);
    thumbQueue.delete(page);
    for(const t of visibleThumbs.get(page)||[])putThumb(t,url);
  }catch(e){if(epoch===state.epoch)$('status').textContent=e.message}
  finally{
    if(epoch===state.epoch){
      thumbTasks.delete(lane);thumbBusy=thumbTasks.size>0;pumpThumbs();
    }
  }
}
function createThumb(n,grid){
  const t=button('','','','thumb');t.dataset.page=n;
  t.setAttribute('aria-label',n+' ページ');
  t.append(el('div'),el('span','',String(n)));
  if(!grid)return {node:t,t};
  t.title=n+' ページ　ダブルクリックで閲覧';
  const node=el('div','cell');node.dataset.n=n;t.draggable=true;
  node.append(t);
  // The three action buttons are hidden on almost every cell. Don't
  // parse and mount their SVGs while scrolling through the document.
  node.onpointerenter=t.onfocus=()=>showPageActions(node);
  return {node,t};
}
function showPageActions(node){
  if(node.childElementCount>1)return;
  const n=Number(node.dataset.n);
  const tools=el('div','tools');
  for(const [act,name,glyph] of [['rotateRight','右回転','right'],['rotateLeft','左回転','left'],['deletePages','削除','trash']]){
    const b=button(act,'',glyph,'bare');b.title=name;
    b.setAttribute('aria-label',n+' ページを'+name);
    if(act==='deletePages'){b.classList.add('danger');b.disabled=state.pages.size===total()&&state.pages.has(n)}
    tools.append(b);
  }
  node.append(tools);
}
// The strip is shared with the document view. In the organizer its zoom
// controls change the thumbnail density without touching the document scale.
let gridZoom=0;
function updateGridZoom(grid){
  const strip=$('strip'),key=grid?String(gridZoom):'doc';
  if(strip.dataset.zoomMode===key)return;
  strip.dataset.zoomMode=key;
  if(grid)for(const b of $('gridSizes').children){
    const selected=b.dataset.size===key;
    b.classList.toggle('on',selected);b.setAttribute('aria-pressed',selected);
  }
  for(const [name,label,normal,limit] of [
    ['zoomIn','サムネイルを拡大','拡大  Ctrl++',1],
    ['zoomOut','サムネイルを縮小','縮小  Ctrl+-',-1],
    ['actual','サムネイルを標準サイズに戻す','等倍  Ctrl+1　右クリックで表示設定',null]
  ]){
    const b=strip.querySelector('[data-act="'+name+'"]');
    b.title=grid?label:normal;b.setAttribute('aria-label',b.title);
    b.disabled=grid&&gridZoom===limit;
  }
}
function resizeGrid(value){
  gridZoom=clamp(value,-1,1);
  $('grid').dataset.size=gridZoom;
  updateGridZoom(true);
  updateThumbSelection();
}
function drawThumbs(keepPosition){
  for(const grid of [false,true]){
    const root=$(grid?'grid':'thumbs');
    const list={root,grid,nodes:new Map(),last:0,cols:1,step:0,from:0,to:0};
    if(keepPosition)list.restore=root.scrollTop;
    thumbLists.push(list);
    root.replaceChildren();root.scrollTop=0;
    if(total()>48){
      const spacer=()=>{
        const node=el('div');
        node.setAttribute('aria-hidden','true');node.style.gridColumn='1 / -1';
        return node;
      };
      list.before=spacer();list.after=spacer();
      root.append(list.before,list.after);
    }
    root.onscroll=()=>syncThumbs(list,false);
  }
}
function syncThumbs(list,follow){
  const {root,grid,nodes,before,after}=list;
  if(!usable()||!root.clientWidth){
    for(const item of nodes.values())if(item.visible){
      trackThumb(item.t,false);item.visible=false;
    }
    list.last=list.from=list.to=0;
    return;
  }
  // Measure the CSS tracks after a layout change, never on each scroll tick.
  const nPages=total();
  let scroll=list.restore??root.scrollTop;
  list.restore=null;
  if(follow||!list.step){
    if(!nodes.size){
      const item=createThumb(state.page,grid);nodes.set(state.page,item);
      root.insertBefore(item.node,after||null);
    }
    const sample=nodes.values().next().value.node;
    const style=getComputedStyle(root);
    const gap=parseFloat(style.rowGap)||0;
    const cols=grid?style.gridTemplateColumns.split(' ').length:1;
    const itemHeight=sample.getBoundingClientRect().height;
    const step=itemHeight+parseFloat(getComputedStyle(sample).marginBottom)+gap;
    const pad=parseFloat(style.paddingTop),height=root.clientHeight;
    if(!step||!height)return;
    const rows=Math.ceil(nPages/cols);
    if(list.last===state.page&&list.from&&(state.page<list.from||state.page>list.to)&&
       (cols!==list.cols||step!==list.step)){
      scroll=pad+Math.floor((list.from-1)/cols)*step;
    }else if(follow&&(list.last!==state.page||cols!==list.cols||list.step!==step||height!==list.height)){
      const y=pad+Math.floor((state.page-1)/cols)*step;
      scroll=clamp(scroll,y+itemHeight-height,y);
    }
    const limit=Math.max(0,pad+rows*step-gap+parseFloat(style.paddingBottom)-height);
    Object.assign(list,{cols,step,pad,height,rows,gap,itemHeight,limit});
  }
  const {cols,step,pad,height,rows,gap,itemHeight,limit}=list;
  scroll=clamp(scroll,0,limit);
  // Skip rows where only the label or the outer few pixels of the frame
  // intersect the scroll port. A fractional DPI boundary is not a new row.
  const top=Math.max(0,Math.floor((scroll-pad+step-itemHeight+18)/step));
  const bottom=Math.min(rows,Math.ceil((scroll-pad+height-5)/step));
  const from=top*cols+1,to=Math.min(nPages,bottom*cols);
  if(!follow&&list.from===from&&list.to===to)return;
  const start=before?Math.max(0,top-1):0,end=before?Math.min(rows,bottom+1):rows;
  const first=start*cols+1,last=Math.min(nPages,end*cols);
  if(before&&(follow||list.first!==first||list.lastMounted!==last)){
    before.hidden=!start;after.hidden=end===rows;
    before.style.height=px(Math.max(0,start*step-gap));
    after.style.height=px(Math.max(0,(rows-end)*step-gap));
    for(const [n,{node,t,visible}] of nodes){
      if(n>=first&&n<=last)continue;
      if(visible)trackThumb(t,false);
      node.remove();nodes.delete(n);
    }
  }
  let nextNode=after||null;
  for(let n=last;n>=first;n--){
    let item=nodes.get(n);
    const fresh=!item;
    if(fresh){
      item=createThumb(n,grid);
      nodes.set(n,item);root.insertBefore(item.node,nextNode);
    }
    const {node,t}=item;
    nextNode=node;
    if(item.visible&&(n<from||n>to)){trackThumb(t,false);item.visible=false}
    if(!fresh&&!follow)continue;
    const current=n===state.page,selected=state.pages.has(n);
    if(grid&&current)showPageActions(node);
    t.classList.toggle('selected',selected);
    if(t.classList.contains('current')!==current){
      t.classList.toggle('current',current);
      if(current)t.setAttribute('aria-current','page');else t.removeAttribute('aria-current');
    }
    if(t.tabIndex!==(current?0:-1))t.tabIndex=current?0:-1;
    if(t.getAttribute('aria-pressed')!==String(selected))t.setAttribute('aria-pressed',selected);
  }
  // Enqueue in reading order, not in reverse DOM insertion order.
  for(let n=from;n<=to;n++){
    const item=nodes.get(n);
    if(!item.visible){item.visible=true;trackThumb(item.t,true)}
  }
  Object.assign(list,{first,lastMounted:last,from,to,last:state.page});
  if(follow&&Math.abs(root.scrollTop-scroll)>.5)root.scrollTop=scroll;
  scheduleThumbs(!follow);
}
function updateThumbSelection(){
  if(!usable())return;
  for(const list of thumbLists)syncThumbs(list,true);
}
