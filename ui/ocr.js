// Draft OCR lives separately from the PDF until Apply or Save. A change of model
// must not relabel or replace lines that were already recognized.
const ocr={selecting:false,box:null,pages:new Map(),line:null,anchor:null,selected:new Set(),applied:false,flat:[],rows:new Map()};
const model=()=>$('model').value;
const ocrRows=()=>ocr.flat;
const canAddOCR=l=>!l.preview&&!l.existing&&!l.unchecked;
const hasPendingOCR=()=>!ocr.applied&&ocr.flat.some(l=>canAddOCR(l)&&l.text.trim());
const ocrModified=()=>!ocr.applied&&ocr.flat.some(changed);
const ocrTurn=n=>ocr.applied||!ocr.pages.has(n)?null:ocr.pages.get(n).turn;
const changed=l=>!l.preview&&(l.text!==l.original||l.visible);
const confidence=l=>l.confidence==null?'unknown':l.confidence>=.9?'ok':l.confidence>=.8?'low':'veryLow';
// pdfPaint describes the existing PDF layer. l.visible is an independent
// instruction to paint a user's correction when applying new OCR.
const isPDFText=l=>l.existing&&!l.unchecked&&l.pdfPaint==='visible';
function existingHint(l){
  if(l?.unchecked)return '既存文字との境界を確認できないため、追加を保留します。';
  if(!l?.existing)return '';
  if(isPDFText(l))return '青枠は PDF の表示文字です。訂正は「文字編集」で行えます。';
  if(l.pdfPaint==='invisible')return '同じ位置に透明文字があります。重ねて追加しません。';
  return '同じ位置に既存の文字があります。重ねて追加しません。';
}
const ocrHint='Enter で次へ、Shift+Enter で前へ。空欄は除外します。';
function initOCR(){
  $('ocr').innerHTML=`
    <div class="row"><h2 class="spring">文字認識（OCR）</h2><label id="indexPanel" hidden><input type="checkbox" id="indexToggle" aria-label="自動OCR"><span id="indexProgress"></span></label></div>
    <div id="ocrReviewNotice" hidden>保護された文書のため、認識結果は画面でのみ確認できます。</div>
    <div class="row">
      <label><input type="checkbox" id="orient" checked>向きを自動補正</label>
      <select id="model" aria-label="認識モデル"><option value="standard">標準（PP-OCRv6 small）</option><option value="mixed-v1">伝票用 追加学習版（mixed-v1）</option></select>
    </div>
    <div class="even" id="recognizeActions">
      <button data-act="ocrHere" class="primary" data-i="ocr">このページを認識</button>
      <button data-act="ocrArea" data-i="crop" aria-pressed="false" title="紙面をドラッグして認識結果を絞り込みます。">範囲を指定</button>
      <button data-act="ocrAll">全ページを認識</button>
    </div>
    <div class="row"><h3>認識結果</h3><span class="spring"></span><span id="recognized" class="note"></span><button data-act="clearOCR" class="link" data-i="eraser">クリア</button></div>
    <div class="even ocrWrite"><button data-act="copyLine">選択をコピー</button><button data-act="copyPage">ページをコピー</button><button data-act="ocrFile">全文書き出し</button></div>
    <div id="ocrInfo" class="note"></div>
    <div class="list">
      <div class="head"><span>頁・行</span><div class="legend"><span>読み取った文字</span><div class="dots"><span class="dot ok">90%以上</span><span class="dot low">80〜89%</span><span class="dot veryLow">80%未満</span><span class="dot unknown">不明</span></div></div><span title="緑 90%以上　橙 80〜89%　赤 80%未満　灰 不明">信頼度</span></div>
      <div id="ocrTable" class="table" role="listbox" aria-label="認識結果" aria-multiselectable="true" title="↑ ↓ で移動　Shift を押しながら複数行を選択" tabindex="0"></div>
    </div>
    <div class="row navRow"><h3 id="lineName" class="spring">行を選択してください</h3><button data-act="lineUp" data-i="up" title="前の行" class="bare"></button><button data-act="lineDown" data-i="down" title="次の行" class="bare"></button></div>
    <div id="ocrReviewLine" hidden tabindex="0" aria-label="選択した行の拡大表示"></div>
    <textarea class="ocrWrite" id="lineEdit" rows="2" maxlength="2500" aria-label="認識した文字を訂正" aria-describedby="lineHint" spellcheck="false" autocomplete="off"></textarea>
    <span class="note ocrWrite" id="lineHint"></span>
    <div class="row ocrWrite ocrOptions">
      <label><input type="checkbox" id="visible">この行を紙面でも訂正</label>
      <label title="認識済みの範囲で、既存文字がない箇所だけに透明文字を追加します。"><input type="checkbox" id="includeOCR" checked>保存時に透明文字を追加</label>
    </div>
    <button data-act="applyOCR" class="primary ocrWrite">検索用の文字を反映</button>
  `;

  $('indexToggle').onchange=toggleIndex;
  $('includeOCR').onchange=()=>updateTabLabel(tab);
  $('orient').onchange=()=>{indexSettingsChanged();if(!$('orient').checked){state.auto=false;layout();run(render)}};
  $('model').onchange=()=>{$('exportModel').value=model();indexSettingsChanged()};
  $('lineEdit').oninput=e=>{
    if(!ocr.line||ocr.applied||!canAddOCR(ocr.line))return;
    const before=!!ocr.line.text.trim();
    const value=e.target.value.replace(/[\r\n]+/g,'');
    if(!e.isComposing&&e.target.value!==value){
      const cursor=e.target.value.slice(0,e.target.selectionStart).replace(/[\r\n]+/g,'').length;
      e.target.value=value;e.target.setSelectionRange(cursor,cursor);
    }
    ocr.line.text=value;ocr.line.bridgeEdited=false;
    patchOCRLine(ocr.line,before!==!!value.trim());
  };
  $('lineEdit').onkeydown=e=>{
    if(e.key==='Enter'&&!e.isComposing&&e.keyCode!==229&&!e.ctrlKey&&!e.altKey&&ocr.line&&!e.target.disabled){
      e.preventDefault();run(async()=>{
        const step=e.shiftKey?-1:1;
        let i=ocr.line.order+step;
        while(ocr.flat[i]&&!canAddOCR(ocr.flat[i]))i+=step;
        const next=ocr.flat[i];
        if(!next)return;
        await chooseLine(next);
        if(ocr.line===next&&state.mode==='ocr'&&!$('lineEdit').disabled){$('lineEdit').focus();$('lineEdit').select()}
      });
    }
  };
  $('ocrTable').onkeydown=e=>{
    const i=listTarget(e,$('ocrTable'),ocr.line?.order??-1,ocr.flat.length);
    if(i!==undefined)return run(()=>chooseLine(ocr.flat[i],e));
    if(e.key==='Enter'&&!e.isComposing&&e.keyCode!==229&&!e.ctrlKey&&!e.altKey&&!$('lineEdit').disabled){
      e.preventDefault();$('lineEdit').focus();$('lineEdit').select();
    }
  };
  $('visible').onchange=()=>{
    if(!ocr.line||ocr.applied||!canAddOCR(ocr.line))return;
    ocr.line.visible=$('visible').checked;ocr.line.bridgeEdited=false;
    patchOCRLine(ocr.line,true);
  };
  showOCR();
}
function resetOCR(){
  ocr.selecting=false;ocr.box=null;on('ocrArea',false);
  ocr.pages.clear();ocr.selected.clear();ocr.rows.clear();ocr.flat=[];
  ocr.applied=false;ocr.anchor=null;ocr.line=null;ocr.view=null;ocr.summary=null;
  if($('ocrTable')){
    $('ocrTable').onscroll=null;$('ocrTable').removeAttribute('aria-activedescendant');
    $('ocrTable').replaceChildren();$('lineEdit').value='';
    $('ocrReviewLine').replaceChildren();$('ocrReviewLine').hidden=true;
    $('recognized').textContent='';$('ocrInfo').textContent='';$('lineName').textContent='';
  }
}
// Protected rows contain only a bitmap, geometry and confidence. Do not
// put a transcript in input fields, selection ranges, tooltips or alt text.
function reviewImage(l){
  const img=el('img','reviewBitmap');
  img.alt='';img.draggable=false;img.loading='lazy';
  img.src='data:image/png;base64,'+l.preview;
  return img;
}
function patchRow(l){
  const b=ocr.rows.get(l);if(!b)return;
  if(l.preview){b.children[1].replaceChildren(reviewImage(l));return}
  b.classList.toggle('changed',changed(l));
  b.classList.toggle('existing',l.existing||l.unchecked);
  b.classList.toggle('pdfText',isPDFText(l));
  if(l.existing||l.unchecked)b.children[1].dataset.kind=l.unchecked?'保留':l.pdfPaint==='invisible'?'透明':'既存';
  b.children[1].textContent=l.text||'（除外）';
  b.title=[existingHint(l),l.text].filter(Boolean).join('\n');
}
function patchSelection(l,b){
  b.classList.toggle('otherPage',l.page!==state.page);
  const selected=ocr.selected.has(l);
  b.classList.toggle('selected',selected);b.setAttribute('aria-selected',String(selected));
}
function indexOCR(){
  ocr.flat=Array.from(ocr.pages.keys()).sort((a,b)=>a-b).flatMap(n=>ocr.pages.get(n).lines);
  ocr.flat.forEach((line,i)=>line.order=i);
  ocr.rows.clear();ocr.summary=null;
  selectPageLine();
  const table=$('ocrTable');
  table.removeAttribute('aria-activedescendant');
  ocr.view=mountRows(table,ocr.flat,(l,i)=>{
    const b=button('','','','item '+confidence(l));
    b.setAttribute('role','option');b.tabIndex=-1;b.id='ocr-row-'+i;
    b.setAttribute('aria-posinset',i+1);b.setAttribute('aria-setsize',ocr.flat.length);
    const id=l.page+'・'+String(l.index+1).padStart(2,'0');
    b.append(el('span','',id),el('span'),el('span','',l.confidence==null?'—':Math.round(l.confidence*100)+'%'));
    b.onclick=e=>{table.focus({preventScroll:true});run(()=>chooseLine(l,e))};
    b.ondblclick=()=>{if(!$('lineEdit').disabled){$('lineEdit').focus();$('lineEdit').select()}};
    ocr.rows.set(l,b);patchRow(l);patchSelection(l,b);return b;
  },ocr.flat.length>80,l=>ocr.rows.delete(l));
}
function selectPageLine(){
  const rows=ocr.pages.get(state.page)?.lines;
  ocr.line=rows?.find(canAddOCR)||rows?.[0]||null;ocr.anchor=ocr.line;
  ocr.selected.clear();if(ocr.line)ocr.selected.add(ocr.line);
}
async function chooseLine(l,e={}){
  if(!l||state.cmd||ocr.flat[l.order]!==l)return;
  if(e.shiftKey&&ocr.anchor){
    const start=ocr.anchor.order,end=l.order;
    ocr.selected=new Set(ocr.flat.slice(Math.min(start,end),Math.max(start,end)+1));
  }else if(e.ctrlKey){
    if(ocr.selected.has(l)&&ocr.selected.size>1){ocr.selected.delete(l);l=Array.from(ocr.selected).at(-1)}
    else ocr.selected.add(l);
    ocr.anchor=l;
  }else{ocr.selected=new Set([l]);ocr.anchor=l}
  ocr.line=l;
  if(state.page!==l.page)await go(l.page,{},true);
  else{showOCR();refreshOCRSelection()}
  if(ocr.line!==l||state.page!==l.page||state.mode!=='ocr')return;
  const target=layer()?.querySelector('.selected');
  if(target){
    const r=target.getBoundingClientRect(),v=$('viewport').getBoundingClientRect();
    if(r.top<v.top||r.bottom>v.bottom||r.left<v.left||r.right>v.right){
      state.x+=v.left+v.width/2-r.left-r.width/2;state.y+=v.top+v.height/2-r.top-r.height/2;scaleStage();
    }
  }
}
function nextLine(by){
  return chooseLine(ocr.flat[clamp((ocr.line?.order??-1)+by,0,ocr.flat.length-1)]);
}
// Editing a non-empty line does not change the totals. Recalculate only
// when a result set changes, a line becomes empty or its visibility changes.
function summarizeOCR(){
  const models=new Set();
  let count=0,visible=false,existing=false,turnCount=0;
  for(const page of ocr.pages.values()){
    const before=count;
    models.add(page.model);
    for(const l of page.lines){
      if(l.existing)existing=true;
      if(!canAddOCR(l)||!l.text.trim())continue;
      count++;if(l.visible)visible=true;
    }
    if(page.turn&&count>before)turnCount++;
  }
  return {count,visible,existing,turnCount,actual:[...models].join(' / ')};
}
function showOCR(focus=true){
  // Page navigation can also happen while another mode is active.
  if(focus&&ocr.line?.page!==state.page)selectPageLine();
  const d=ocr.pages.get(state.page),l=ocr.line,locked=!editable()||ocr.applied;
  const review=!!state.doc?.protected;
  $('ocr').classList.toggle('reviewOnly',review);
  $('ocrReviewNotice').hidden=!review;
  findButton('clearOCR').title=review?'画面の認識結果を消去します。':'一覧と訂正を消去し、対象ページを今回の保存候補から外します。';
  const {turnCount,actual,count,visible,existing:hasExisting}=ocr.summary??=summarizeOCR();
  $('recognized').textContent=ocr.flat.length?'全 '+ocr.flat.length+' 行　'+actual:'';
  const existing=d?.lines.filter(l=>l.existing).length||0;
  const status=[state.page+' ページ'];
  if(d){
    if(d.region)status.push('選択範囲');
    if(d.turn)status.push('右に '+d.turn+'° 回転');
    status.push(d.cached?'メモリから再利用':(d.ms/1000).toFixed(2)+' 秒');
    if(existing)status.push('既存 '+existing+' 行');
    const held=d.lines.filter(l=>l.unchecked).length;
    if(held)status.push('保留 '+held+' 行');
    if(!ocr.applied&&turnCount)status.push('補正予定 '+turnCount+' ページ');
  }else status.push(pageIndexLabel());
  $('ocrInfo').textContent=ocr.selecting?'紙面をドラッグして範囲を指定します。Esc で解除':status.join('　');
  if(!ocr.selecting&&d?.lines.some(isPDFText))$('ocrInfo').append(el('span','pdfTextKey','青枠は既存の表示文字'));
  if(!ocr.flat.length){
    const empty=el('div','empty');
    empty.innerHTML=icon('ocr')+'<br>'+(d?.region?'範囲内に文字がありません。別の範囲を指定してください。':d?'このページから文字を読み取れませんでした。':'認識すると、ここに行ごとの文字と信頼度が表示されます。');
    $('ocrTable').replaceChildren(empty);
  }
  off('clearOCR',!ocr.pages.size);
  off('copyLine',!editable()||!l);off('copyPage',!editable()||!d?.lines.length);off('ocrFile',!editable()||!ocr.flat.length);
  const index=l?.order??-1;
  off('lineUp',index<=0);off('lineDown',!ocr.flat.length||index+1===ocr.flat.length);
  $('lineName').textContent=l?l.page+' ページ　'+(l.index+1)+' 行目'+(ocr.selected.size>1?'　'+ocr.selected.size+' 行を選択':''):
    ocr.flat.length?'このページに認識結果はありません':'行を選択してください';
  $('lineEdit').disabled=locked||!l||!canAddOCR(l);
  $('visible').disabled=$('lineEdit').disabled;$('visible').checked=!!l?.visible;
  $('lineHint').textContent=existingHint(l)||(ocr.applied?'反映済みです。Ctrl+Z で元に戻せます。'
    :l?.visible?'白い背景に訂正を表示します。元の画像は残ります。':ocrHint);
  if(focus){
    $('lineEdit').value=review?'':l?.text||'';
    const detail=$('ocrReviewLine');
    detail.hidden=!review||!l?.preview;
    detail.replaceChildren(...(detail.hidden?[]:[reviewImage(l)]));
    detail.scrollLeft=0;
    const table=$('ocrTable');
    table.removeAttribute('aria-activedescendant');
    ocr.view?.reveal(index);
    if(index>=0)table.setAttribute('aria-activedescendant','ocr-row-'+index);
    for(const [row,b] of ocr.rows)patchSelection(row,b);
  }
  const b=findButton('applyOCR');
  b.disabled=locked||!d||!count;
  b.textContent=ocr.applied?'反映済み':!editable()?'保護された文書は表示専用です'
    :ocr.flat.length&&!count?'追加する文字がありません'
    :(visible?'紙面と':turnCount?'向きと':'')+'検索用の文字を反映'
      +(count&&hasExisting?'（'+count+' 行）':'');
}
const recognitionMarks=new WeakMap();
const lineTitle=l=>[(l.index+1)+' 行目'+(l.preview?'':'　'+l.text),existingHint(l)].filter(Boolean).join('\n');
function refreshOCRSelection(){
  const marks=recognitionMarks.get(layer());
  if(!marks)return drawLayers();
  for(const [l,mark] of marks){
    mark.box.classList.toggle('selected',l===ocr.line);
    mark.box.classList.toggle('grouped',ocr.selected.has(l));
  }
}
function patchOCRLine(l,summaryChanged){
  updateTabLabel(tab);
  if(searchJob){
    // Invalidate an in-flight search immediately. Coalesce IME input
    // rather than rebuilding the reviewed rows for each keystroke.
    const job=searchJob,token={};
    job.checked.set(l.page,token);
    setTimeout(()=>{
      if(job===searchJob&&job.checked.get(l.page)===token)clearManualSearch([l.page],true);
    },140);
  }
  patchRow(l);
  if(summaryChanged){ocr.summary=null;showOCR(false)}
  const area=layer(),mark=recognitionMarks.get(area)?.get(l);
  if(!mark)return;
  mark.box.title=lineTitle(l);
  mark.proof?.remove();
  mark.proof=l.visible?proof(area,l,mark.box):null;
}
function proof(area,l,before=null){
  if(!l.text.trim()||l.angle||ocr.applied)return;
  const node=el('div','proof'),inner=el('span','',l.text);
  place(node,l.bbox,l.page);area.insertBefore(node,before);node.append(inner);
  const [x,y,r,b]=l.bbox,scale=state.zoom*96/72;
  inner.style.fontSize=px((b-y)*scale*.95);
  inner.style.transform='scaleX('+(r-x)*scale/Math.max(1,inner.offsetWidth)+')';
  return node;
}
function drawRecognition(area){
  const marks=new Map();recognitionMarks.set(area,marks);
  area.classList.toggle('selectArea',ocr.selecting);
  const scope=ocr.selecting?ocr.box:!ocr.applied&&ocr.pages.get(state.page)?.region;
  if(scope){
    const frame=el('div','ocrScope');
    place(frame,scope);area.append(frame);
  }
  if(ocr.selecting)return;
  if(state.drawer)ocr.view?.resize();
  for(const l of ocr.pages.get(state.page)?.lines||[]){
    const box=el('div','markBox ocrMark '+(isPDFText(l)?'pdfText':confidence(l)));
    marks.set(l,{box,proof:l.visible?proof(area,l):null});
    place(box,l.bbox);
    box.classList.toggle('selected',l===ocr.line);
    box.classList.toggle('grouped',ocr.selected.has(l));
    box.classList.toggle('inside',l.bbox[0]<25);
    box.dataset.number=l.index+1;
    box.onclick=e=>{if(!ignoreClick)run(()=>chooseLine(l,e))};
    box.ondblclick=()=>{if(!$('lineEdit').disabled){$('lineEdit').focus();$('lineEdit').select()}};
    box.title=lineTitle(l);
    area.append(box);
  }
}

async function rotatePreview(automatic){
  const page=state.page;
  const previous=state.angles.get(page),wasAuto=state.auto,wasOrient=$('orient').checked;
  if(automatic){
    state.auto=!state.auto;
    if(!state.auto){layout();return render()}
    $('orient').checked=true;
    if(state.mode==='ocr')state.angles.delete(page);
  }else state.angles.set(page,(visibleAngle(page)+90)%360);
  if(previous!==state.angles.get(page)||wasOrient!==$('orient').checked)indexSettingsChanged();
  if(state.mode==='ocr'&&!ocr.applied&&ocr.pages.has(page)){
    const valid=await recognize([page],ocr.pages.get(page)?.region);
    if(!valid){
      if(previous==null)state.angles.delete(page);else state.angles.set(page,previous);
      state.auto=wasAuto;$('orient').checked=wasOrient;indexSettingsChanged();
    }
  }
  resetView();layout();return render();
}
function selectOCRRegion(enabled){
  ocr.selecting=enabled;ocr.box=null;on('ocrArea',enabled);
  showOCR(false);drawLayers();
}
function moveOCRRegion([x,y],[u,v]){
  ocr.box=[Math.min(x,u),Math.min(y,v),Math.max(x,u),Math.max(y,v)];
  drawLayers();
}
async function finishOCRRegion(){
  const region=ocr.box;
  if(!region||region[2]-region[0]<2||region[3]-region[1]<2)return toast('文字を囲むようにドラッグしてください。');
  selectOCRRegion(false);
  await recognize([state.page],region);
}
function recognitionOptions(page,modelName,region){
  const manual=state.angles.get(page),orient=manual==null&&$('orient').checked;
  return {page,model:modelName,manual,orient,region,review:true};
}
function recognitionKey(opts){
  return JSON.stringify([state.doc.rev,opts.model,opts.manual??(opts.orient?'auto':0),opts.region]);
}
function currentDraft(opts){
  const draft=!ocr.applied&&ocr.pages.get(opts.page);
  return draft&&draft.key===recognitionKey(opts)?draft:null;
}
function reviewItem(opts,res){
  const {page,region}=opts;
  if(!!res.displayOnly!==state.doc.protected||
    (res.displayOnly&&res.lines.some(l=>!l.preview||'text' in l||'words' in l)))
    throw new Error('文書の権限に合わない認識結果を破棄しました。');
  const [w,h]=points(page);
  const lines=res.lines.map((l,i)=>({
    page,index:l.index??i,angle:l.angle,
    ...(res.displayOnly?{preview:l.preview}:{text:l.text,original:l.text,visible:false,
      existing:l.existing,pdfPaint:l.pdfPaint,continuation:l.continuation,unchecked:!!res.coverageError||l.unchecked}),
    bbox:l.bbox.map((v,j)=>clamp(v,0,j%2?h:w)),confidence:l.confidence
  })).filter(l=>l.bbox[2]-l.bbox[0]>.21&&l.bbox[3]-l.bbox[1]>.21);
  return {page,ms:res.ms,model:res.model,angle:res.angle,cached:res.cached,coverageError:res.coverageError,
    key:recognitionKey(opts),region,opts,turn:opts.manual??(opts.orient?(360-res.angle)%360:0),lines};
}
function addReview(item){
  ocr.pages.set(item.page,item);
  // Even a region request populates a full-page cache. Only save the
  // explicit scope and never fill the rest after clearing the draft.
  if(!state.doc.protected)setIndexExcluded(item.page,true);
  if(searchJob)clearManualSearch([item.page],true);
}
async function recognize(pages,region){
  if(!usable()||state.mode!=='ocr')return;
  if(ocr.selecting)selectOCRRegion(false);
  const modelName=model(),originalPage=state.page;
  const options=n=>recognitionOptions(n,modelName,region);
  if(!ocr.applied&&pages.some(n=>ocr.pages.get(n)?.lines.some(changed)&&!currentDraft(options(n)))
     &&!await promptUser('認識結果を切り替えますか？','対象ページの訂正を、指定した範囲・条件の結果で置き換えます。',['キャンセル','切り替える']))return;
  const results=[],empty=[],errors=[];
  let stopped=false;
  await busy('文字を認識しています…',async task=>{
    for(const page of pages){
      if(task.cancel){stopped=true;break}
      busyInfo('文字を認識中　'+page+' / '+total()+' ページ　'+modelName);
      try{
        const opts=options(page),draft=currentDraft(opts);
        // Keep unsaved corrections when the same button is pressed again.
        if(draft){if(!draft.lines.length)empty.push(page);results.push({...draft,cached:true});continue}
        const res=await readOCR(opts);
        if(task.cancel){stopped=true;break}
        const item=reviewItem(opts,res);
        if(res.coverageError)errors.push(page+' ページ　認識は完了しましたが、既存文字の位置を確認できません。コピーのみ可能です。'+res.coverageError);
        if(!item.lines.length)empty.push(page);
        results.push(item);
      }catch(e){errors.push(page+' ページ　'+e.message);if(errors.length>=3)break}
    }
  },true);
  if(results.length){
    if(ocr.applied)resetOCR();
    for(const item of results)addReview(item);
    paintIndex();
    indexOCR();showOCR();updateTabLabel(tab);
    const n=results.find(r=>r.page===originalPage)?.page||results[0].page;
    await go(n);
  }
  const message=[];
  if(stopped)message.push('認識を中止しました。');
  const reused=results.filter(r=>r.cached).length;
  if(pages.length>1&&reused)message.push(reused+' ページの認識結果を再利用しました。');
  if(empty.length)message.push(region?'選択範囲に文字が見つかりませんでした。':'読み取れなかったページ　'+pageSpec(empty));
  if(message.length)toast(message.join('\n'),5200);
  if(errors.length)await promptUser('認識結果の確認',errors.join('\n'),['閉じる']);
  return results.length>0;
}
async function applyOCR(){
  if(!editable()||!hasPendingOCR()||!ocr.pages.has(state.page))return;
  const {count,visible}=summarizeOCR();
  if(!count)return toast('反映する文字がありません。');
  if(visible&&!await promptUser('紙面にも訂正を反映しますか？','指定した行に白い背景と文字を重ねます。元の画像や図は PDF 内に残ります。機密情報の削除には使えません。',['キャンセル','反映する']))return;
  const applied=await mutate('ocrApply',{},state.page,commitReview);
  if(applied&&ocr.applied)toast(count+' 行を反映しました。Ctrl+F で検索、Ctrl+S で別名保存できます。');
}
function commitReview(){
    ocr.applied=true;ocr.summary=null;
    state.auto=false;
    for(const r of ocr.pages.values()){
      if(!r.turn||!r.lines.some(l=>canAddOCR(l)&&l.text.trim()))continue;
      const [nw,nh]=points(r.page);
      for(const l of r.lines){
        const [x,y,a,b]=l.bbox;
        if(r.turn===90)l.bbox=[nw-b,x,nw-y,a];
        else if(r.turn===180)l.bbox=[nw-a,nh-b,nw-x,nh-y];
        else if(r.turn===270)l.bbox=[y,nh-a,b,nh-x];
        l.angle=(l.angle+r.turn)%360;
      }
      r.turn=0;
    }
}
// The named-pipe adapter calls this inside the authorized tab only. All
// command validation and draft changes pass through the same Rust session.
// Keep human corrections and scope selections intact on conflicting writes.
async function handleBridgeOCR(op,body){
  if(!editable()||!state.doc.extract)throw new Error('この文書では OCR の下書きを操作できません。');
  const page=body.page;
  const manual=!ocr.applied&&ocr.pages.get(page);
  const human=l=>changed(l)&&!l.bridgeEdited;
  if(op==='ocrApply'){
    if(!hasPendingOCR())throw new Error('反映する OCR の文字がありません。');
    if(ocr.flat.some(human))throw new Error('画面で編集中の OCR 訂正があります。');
    if(!await mutate('ocrApply',{},state.page,commitReview))throw new Error('OCR の反映を中止しました。');
    return state.doc;
  }
  if(op==='ocrClear'&&!ocr.applied&&[...ocr.pages.values()].some(r=>
      (page==null||page===r.page)&&(!r.bridgeDraft||r.lines.some(human))))
    throw new Error('画面で選択または訂正した OCR の下書きはクリアできません。');
  const line=op==='ocrCorrect'&&manual?.lines?.find(l=>l.index===body.index);
  if(op==='ocrCorrect'&&(!line||!canAddOCR(line)||human(line)))
    throw new Error('対象行がないか、既存文字、保留中または画面で訂正した行です。');
  return busy('OCR の下書きを確認しています…',async()=>{
    const ocrState=snapshotOCR({automatic:op==='ocrList',details:op==='ocrCorrect'||op==='ocrList',page});
    const result=await request(op,{...body,ocrState});
    if(op==='ocrList')return result;
    if(op==='ocrRecognize'){
      const opts={page,model:result.model,orient:result.orient,manual:result.manual??undefined,
        region:result.region??undefined,review:true};
      if(!manual){
        const item=reviewItem(opts,result);
        item.bridgeDraft=true;
        if(ocr.applied)resetOCR();
        addReview(item);indexOCR();
      }
      if(background)background.bytes=Math.max(background.bytes,result.cacheBytes||0);
      paintIndex();
    }else if(op==='ocrCorrect'){
      line.text=result.text;line.visible=result.visible;line.bridgeEdited=true;
      patchOCRLine(line,true);
    }else if(op==='ocrClear'){
      for(const n of result.cleared)ocr.pages.delete(n);
      if(ocr.pages.size)indexOCR();else resetOCR();
      await clearManualSearch(result.cleared);
    }else if(op==='ocrExclude'){
      setIndexExcluded(page,result.excluded);
      await clearManualSearch([page],true);
      paintIndex();scheduleIndex(background,50);
    }
    showOCR();updateTabLabel(tab);
    if(state.mode==='ocr')await renderAfterChange();
    return result;
  });
}
async function clearOCR(){
  let pageOnly=false;
  if(ocr.pages.size>1&&ocr.pages.has(state.page)){
    const answer=await promptUser('認識結果をクリア',state.doc.protected?'画面の認識結果を消去する範囲を指定してください。':'クリアする範囲を指定してください。PDF に反映済みの文字は残ります。',['キャンセル','すべて','このページ']);
    if(!answer)return;pageOnly=answer===2;
  }
  if(!ocr.applied&&ocr.flat.some(l=>(!pageOnly||l.page===state.page)&&changed(l))
    &&!await promptUser('訂正を破棄しますか？','反映前の訂正もクリアされます。',['キャンセル','クリア']))return;
  const cleared=pageOnly?[state.page]:[...ocr.pages.keys()];
  if(pageOnly){ocr.pages.delete(state.page);indexOCR()}else resetOCR();
  await clearManualSearch(cleared);
  showOCR();updateTabLabel(tab);await render();
  toast(state.doc.protected?'画面の認識結果をクリアしました。':'一覧をクリアしました。認識データはファイルを閉じるまで再利用できます。');
}
function linesText(rows){
  const parts=[];let last;
  for(const line of rows){
    if(!line.text?.trim())continue;
    if(parts.length&&!(line.continuation&&line.page===last.page&&line.index===last.index+1))parts.push('\r\n');
    parts.push(line.text);last=line;
  }
  return parts.join('');
}
function exportOCRText(){
  if(!editable())return '';
  return [...ocr.pages.keys()].sort((a,b)=>a-b).map(n=>linesText(ocr.pages.get(n).lines)).filter(Boolean).join('\r\n\r\n');
}
Object.assign(actions,{
  ocrHere:()=>recognize([state.page]),ocrAll:()=>recognize(allPages()),
  ocrArea:()=>selectOCRRegion(!ocr.selecting),
  applyOCR,clearOCR,lineUp:()=>nextLine(-1),lineDown:()=>nextLine(1),
  copyLine:()=>editable()&&copy(linesText(ocr.flat.filter(l=>ocr.selected.has(l)))),
  copyPage:()=>editable()&&copy(linesText(ocr.pages.get(state.page)?.lines||[])),
  ocrFile:async()=>{
    if(!editable())return;
    const result=await native('textFile',{suggestion:stem()+'_OCR',text:exportOCRText()});
    if(result)toast('書き出しました　'+result.name);
  }
});
