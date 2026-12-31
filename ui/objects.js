// All modes use displayed page points. Only "image" can send an object ID
// to the mutation API. The other modes operate on rendered regions.
const pictureModes={
  image:{action:'pickImages',op:'imageBoxes',title:'画像'},
  figure:{action:'pickFigures',op:'figureBoxes',title:'図・イラスト'},
  object:{action:'pickObjects',op:'objectBoxes',title:'オブジェクト'}
};
const objectKinds={image:'画像',text:'文字',path:'線・塗り',shading:'グラデーション',form:'フォーム'};
const objectColors={image:'#6932ca',text:'#c36000',path:'#016ed5',shading:'#b12262',form:'#00816d'};
const pictures={mode:'image',epoch:-1,cache:new Map(),requests:new Map(),badges:null,filter:'all',overlay:null};
const figureMode=()=>state.mode==='image'&&pictures.mode==='figure';
const objectMode=()=>state.mode==='image'&&pictures.mode==='object';
const regionMode=()=>figureMode()||objectMode();
const manualRegion=()=>regionMode()&&edit.action==='region';
// A figure's suggested box is adjustable. An inspected PDF object retains
// its original geometry, so only a separately drawn box can be adjusted.
const adjustableRegion=()=>figureMode()||manualRegion();
function currentRegion(){
  return adjustableRegion()?{manual:manualRegion(),box:edit.box?.slice()}:null;
}

function resetPictureModes(){
  // Cached bounds live only on this page and document revision.
  pictures.cache=new Map();pictures.requests=new Map();pictures.badges=null;pictures.overlay=null;
  for(const mode of Object.keys(pictureModes))pictureBadge(mode);
  pictures.menu=null;
  if(!state.doc||pictures.epoch!==state.epoch){
    pictures.epoch=state.epoch;pictures.mode='image';pictures.filter='all';
    edit.visibleOnly=false;
  }
}
function pictureBadge(mode,count){
  const button=findButton(pictureModes[mode].action);
  if(!button)return;
  let badge='…',text='集計中';
  if(count===null){badge='—';text='集計できませんでした'}
  else if(Number.isInteger(count)){
    badge=count>=100?'99+':String(count);
    text=count.toLocaleString('ja-JP')+' 件';
  }
  const title=button.firstChild.textContent+'　'+text;
  if(title===button.title)return;
  button.querySelector('.modeBadge').textContent=badge;
  button.title=title;
  button.setAttribute('aria-label',title);
}

// A click during the background scan shares its request. Only the current
// page can publish results, even after a quick round trip to the same page.
function pictureBoxes(mode){
  const {cache,requests}=pictures;
  if(requests.has(mode))return requests.get(mode);
  const job=pageData(pictureModes[mode].op,{page:state.page}).then(data=>{
    if(cache!==pictures.cache)return;
    let all;
    if(mode==='image')all=data.map(o=>({...o,locked:o.grouped||!o.visible}));
    if(mode==='figure')all=data.boxes.map((bbox,id)=>({bbox,visible:bbox,id,locked:true}));
    if(mode==='object')all=data.map((o,id)=>({...o,id,locked:true}));
    const clipped=all.some(o=>!o.visible||o.bbox.some((v,i)=>Math.abs(v-o.visible[i])>.05));
    const visible=clipped?all.filter(o=>o.visible).map(o=>({...o,bbox:o.visible})):all;
    const rows={all,visible,clipped};
    cache.set(mode,rows);
    const visibleOnly=mode===pictures.mode?edit.visibleOnly:mode==='object';
    pictureBadge(mode,visibleOnly?visible.length:all.length);
    return rows;
  }).catch(error=>{
    if(cache===pictures.cache)pictureBadge(mode,null);
    throw error;
  }).finally(()=>requests.delete(mode));
  requests.set(mode,job);
  return job;
}
async function loadPictureBadges(cache){
  // Debounce navigation. Keep the large inspector list lazy and prioritize
  // rendering the selected mode over counting the two other modes.
  await sleep(75);
  for(const mode of Object.keys(pictureModes)){
    if(cache!==pictures.cache)return;
    if(cache.has(mode)||pictures.requests.has(mode)||mode===pictures.mode)continue;
    try{
      if(mode==='object'){
        const n=await pageData('objectBoxes',{page:state.page,detail:false});
        if(cache===pictures.cache&&!cache.has(mode))pictureBadge(mode,n);
      }else await pictureBoxes(mode);
    }catch{
      // Do not interrupt editing if another mode is unavailable.
      if(cache===pictures.cache&&!cache.has(mode))pictureBadge(mode,null);
    }
  }
}
async function changePictureMode(mode){
  if(printOnly()&&mode!=='image')return;
  if(state.mode!=='image'||!pictureModes[mode])return;
  if(pictures.mode===mode&&(edit.images||edit.loading))return;
  if(!await confirmEditLoss())return;
  if(edit.images){
    if(!manualRegion())edit.images.selected=edit.item?.id;
    edit.images.scope=edit.visibleOnly;
    edit.images.region=currentRegion();
  }
  pictures.mode=mode;pictures.overlay=null;
  edit.items=[];edit.item=null;edit.box=null;edit.changed=false;edit.action='move';
  edit.loading=null;edit.images=pictures.cache.get(mode)||null;
  edit.visibleOnly=edit.images?.scope??(mode==='object');
  if(edit.images){
    selectPictureId(edit.images.selected,edit.images.region);
  }else{
    drawLayers();
    await loadImageBoxes(state.frame);
  }
}
async function loadImageBoxes(frame){
  const mode=pictures.mode;
  if(!edit.loading){
    editTools();
    edit.loading=pictureBoxes(mode);
    if(!printOnly())pictures.badges??=loadPictureBadges(pictures.cache);
  }
  const pending=edit.loading;
  try{
    const rows=await pending;
    // Ignore stale responses across mode switches, navigation and undo.
    if(frame!==state.frame||pending!==edit.loading||mode!==pictures.mode)return;
    edit.images=rows;
    edit.loading=null;
    editTools();drawLayers();
  }catch(error){
    if(frame===state.frame&&pending===edit.loading){
      edit.loading=null;
      $('imageList').replaceChildren(el('div','empty',error.message));
      throw error;
    }
  }
}
function imageItems(){
  const rows=edit.images?.[edit.visibleOnly?'visible':'all']||[];
  if(!objectMode()||pictures.filter==='all'||!edit.images)return rows;
  // The filtered array is also the identity of the list and its overlay.
  const previous=edit.images.filtered;
  if(previous?.rows===rows&&previous.kind===pictures.filter)return previous.items;
  const items=rows.filter(o=>o.kind===pictures.filter);
  edit.images.filtered={rows,kind:pictures.filter,items};
  return items;
}
function selectPictureId(id,region){
  const selected=region?.manual?null:imageItems().find(row=>row.id===id);
  edit.item=selected||null;edit.box=region?.box?.slice()||selected?.bbox.slice()||null;
  edit.action=region?.manual?'region':'move';edit.changed=false;
  editTools();drawLayers();
}
async function changeImageScope(visibleOnly){
  if(edit.visibleOnly===visibleOnly||!edit.images||!await confirmEditLoss())return;
  edit.visibleOnly=visibleOnly;
  pictureBadge(pictures.mode,visibleOnly?edit.images.visible.length:edit.images.all.length);
  selectPictureId(edit.item?.id,currentRegion());
}
function changeObjectFilter(kind){
  if(!objectMode()||!edit.images)return;
  pictures.filter=kind;
  selectPictureId(edit.item?.id,currentRegion());
}
function pickedRegion(){
  return adjustableRegion()?edit.box:edit.item?.visible;
}
function pictureTitle(row){
  return (row.kind?objectKinds[row.kind]:figureMode()?'図':'画像')+'　'+itemInfo(row);
}
function pictureTag(row){
  if(row.hidden)return '透明';
  if(!row.visible)return '表示外';
  if(row.depth)return '階層 '+(row.depth+1);
  return row.grouped?'グループ内':'';
}
function pictureControls(items){
  for(const [kind,mode] of Object.entries(pictureModes))on(mode.action,pictures.mode===kind);
  $('image').dataset.mode=pictures.mode;
  findButton('addImage').hidden=regionMode();
  const manual=manualRegion();
  const draw=findButton('drawFigure');
  draw.hidden=!regionMode();
  draw.title=manual?'範囲指定を終了します（Esc）':'紙面をドラッグしてコピー・OCR の範囲を指定します。';
  on('drawFigure',manual);
  off('drawFigure',!edit.images);
  $('objectFilter').hidden=!objectMode();
  if(objectMode()&&pictures.menu!==items){
    pictures.menu=items;
    const select=$('objectKind');
    const counts={};
    for(const o of edit.images?.all||[]){
      const pair=counts[o.kind]??=[0,0];
      pair[0]++;if(o.visible)pair[1]++;
    }
    select.replaceChildren(new Option('すべて','all'));
    for(const [kind,label] of Object.entries(objectKinds)){
      const count=counts[kind]?.[edit.visibleOnly?1:0]||0;
      if(count||kind===pictures.filter)select.add(new Option(label+'　'+count.toLocaleString()+' 件',kind));
    }
    select.value=pictures.filter;select.disabled=!edit.images;
  }
  $('imageScope').hidden=!edit.images?.clipped;
  if(edit.images?.clipped){
    on('originalBounds',!edit.visibleOnly);on('visibleBounds',edit.visibleOnly);
    const original=findButton('originalBounds');
    original.textContent=(objectMode()?'元の枠':'元画像')+'　'+edit.images.all.length.toLocaleString();
    original.title=objectMode()?'用紙外と透明文字を含むすべての配置':'切り抜く前の元画像の枠';
    findButton('visibleBounds').textContent='表示部分　'+edit.images.visible.length.toLocaleString();
  }
  const title=pictureModes[pictures.mode].title;
  $('imageCount').textContent=title+'　'+items.length.toLocaleString()+' 件';
  $('imageRecognition').hidden=edit.action==='add'||!state.doc?.extract;
  $('imageOCR').hidden=$('imageRecognition').hidden;
  $('imageAreaOCR').hidden=$('imageOCR').hidden||(!items.length&&!manual);
  $('imageAreaOCR').textContent=regionMode()?'選択範囲を OCR':'選択画像を OCR';
  $('imageAreaOCR').title=regionMode()?'選択した範囲の紙面を認識':'選択した画像の表示部分だけを認識';
  const copy=$('imageForm').querySelector('[data-act=copyObj]');
  copy.innerHTML=icon('copy')+(regionMode()?'範囲をコピー':'コピー');
  copy.title=regionMode()?'選択範囲を紙面の見た目でコピー':'選択画像の表示部分をコピー';
  off('ocrImageArea',!pickedRegion());
}

// Share the viewport between the object inspector, dense text pages and
// long OCR results. Retain overlapping rows on scroll so a button under
// the pointer, a focused control or a decoded preview stays intact.
function mountRows(list,items,makeRow,virtual,onRemove){
  const stride=34,rows=new Map(),body=virtual?el('div','objectRows'):list;
  list.replaceChildren();
  if(virtual){
    body.style.height=px(stride*items.length);
    list.append(body);
  }
  let start=-1,limit=-1,pending;
  function fill(){
    const first=virtual?Math.max(0,Math.floor(list.scrollTop/stride)-6):0;
    const end=virtual?Math.min(items.length,first+Math.max(30,Math.ceil(list.clientHeight/stride)+12)):items.length;
    if(first===start&&end===limit)return;
    start=first;limit=end;
    const active=list.getAttribute('aria-activedescendant');
    let before=null;
    for(const [i,b] of rows){
      if(i>=start&&i<end)continue;
      if(b===document.activeElement||b.tabIndex===0||b.id===active){
        if(i>=end&&(!before||i<Number(before.dataset.index)))before=b;
        continue;
      }
      rows.delete(i);onRemove?.(items[i]);b.remove();
    }
    for(let i=end-1;i>=start;i--){
      if(rows.has(i)){before=rows.get(i);continue}
      const b=makeRow(items[i],i);
      b.dataset.index=i;
      if(virtual)b.style.top=px(i*stride);
      body.insertBefore(b,before);rows.set(i,b);before=b;
    }
  }
  function reveal(i,alignTop=false){
    pending=null;
    if(i<0||i>=items.length)return;
    // The drawer may be closed while the user chooses a mark on paper.
    // Hidden elements ignore scrollTop, so defer only the latest target.
    if(!list.clientHeight){pending=[i,alignTop];return rows.get(i)}
    const row=rows.get(i);
    const top=virtual?i*stride:row.offsetTop-body.firstElementChild.offsetTop;
    const height=virtual?stride:row.offsetHeight;
    if(alignTop||top<list.scrollTop)list.scrollTop=top;
    else if(top+height>list.scrollTop+list.clientHeight)
      list.scrollTop=Math.max(0,top+height-list.clientHeight);
    if(virtual)fill();
    return rows.get(i);
  }
  function resize(){
    if(!list.clientHeight)return;
    if(pending)reveal(...pending);
    else if(virtual)fill();
  }
  list.onscroll=virtual?fill:null;fill();
  return {element:list,rows,reveal,resize};
}
function listTarget(e,list,at,length){
  if(e.isComposing||e.keyCode===229||e.ctrlKey||e.altKey||e.metaKey||!length)return;
  const jump=Math.max(1,Math.floor(list.clientHeight/34));
  const index=({ArrowDown:at+1,ArrowUp:at-1,Home:0,End:length-1,PageDown:at+jump,PageUp:at-jump})[e.key];
  if(!Number.isInteger(index))return;
  e.preventDefault();e.stopPropagation();
  return clamp(index,0,length-1);
}

// A single bounded canvas for the background. Only the selected object's
// outline and number need a DOM element. Hit testing stays in PDF points.
function drawObjects(area){
  const [w,h]=points(),scale=state.zoom*96/72;
  const density=Math.min(scale*devicePixelRatio,3200/Math.max(w,h));
  const key=[pictures.filter,edit.visibleOnly,scale,density].join('/');
  // The selected DOM rectangle moves independently of thousands of
  // outlines underneath. Retain one overlay while this page is active.
  if(pictures.overlay?.key===key){
    area.append(pictures.overlay.canvas);
    return;
  }
  const canvas=el('canvas','objectMap');
  canvas.width=Math.max(1,Math.round(w*density));canvas.height=Math.max(1,Math.round(h*density));
  const ctx=canvas.getContext('2d');
  ctx.scale(canvas.width/w,canvas.height/h);
  ctx.lineWidth=Math.max(.85/scale,.65/density);ctx.globalAlpha=.48;
  for(const row of edit.items){
    if(!row.visible)continue;
    const [l,t,r,b]=row.bbox;
    ctx.strokeStyle=objectColors[row.kind];
    ctx.strokeRect(l,t,r-l,b-t);
  }
  canvas.onclick=e=>{
    if(ignoreClick)return;
    const row=pictureAt(e,null);
    if(row)run(()=>selectObj(row));
  };
  pictures.overlay={key,canvas};
  area.append(canvas);
}
Object.assign(actions,{
  pickImages:()=>changePictureMode('image'),
  pickFigures:()=>changePictureMode('figure'),
  pickObjects:()=>changePictureMode('object'),
  drawFigure:()=>{
    if(!regionMode()||!edit.images)return;
    if(manualRegion())return selectPictureId(edit.images.selected);
    edit.images.selected=edit.item?.id;
    selectPictureId(null,{manual:true});
  }
});
