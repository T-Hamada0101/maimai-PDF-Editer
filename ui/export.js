// Print uses the same imposition plan for both preview and GDI output.
let printPlan=null,face=0,printTicket=0,previewTicket=0,printerTicket=0,printUncommitted=false;
// The main formats are independent presets. Only the secondary formats
// consult the checkboxes, DPI and model inside the disclosure.
const presets={
  html:['HTML','レイアウト保持','図と文字を元の位置に配置'],
  pptx:['PPTX','PowerPoint 編集用','本文と図を個別に編集'],
  txt:['TXT','テキスト','画像内の文字も OCR']
};
const formats={
  docx:['Word 文書','#2556a7','本文を編集できる段落に変換し、原稿のページごとに改ページします。'],
  xlsx:['Excel ブック','#167850','本文のページ・行・文字をシートに並べます。型番の先頭のゼロも保持します。'],
  md:['Markdown','#4b556c','ページ番号を見出しにして、本文を UTF-8 で保存します。'],
  txt:['テキスト','#536580','UTF-8 で保存し、ページを改ページ文字で区切ります。'],
  html:['本文形式','#006e78','本文を読みやすく並べ、ページへのリンクを付けます。'],
  pptx:['原稿忠実','#b33d1c','各ページを画像として固定し、検索用の文字を重ねます。'],
  png:['PNG 画像','#7852a9','紙面を画像として出力します。複数ページは ZIP にまとめます。'],
  jpg:['JPEG 画像','#93467c','紙面を JPEG で出力します。複数ページは ZIP にまとめます。']
};
let format='html',simpleOutput=false;
function initExport(){
  $('convert').innerHTML=`
    <h2>変換</h2><h3 id="presetTitle">書き出し形式</h3>
    <div id="formats" role="group" aria-labelledby="presetTitle"></div>
    <details id="simpleExport">
      <summary><strong>簡易出力</strong><span id="simpleSummary" class="note"></span><span data-i="down"></span></summary>
      <div id="simpleBody">
        <div id="simpleFormats" role="group" aria-label="簡易出力の形式"></div>
        <div class="note" id="formatNote"></div>
        <label id="ocrOption" hidden title="書き出すページだけを認識し、既存文字と重ならない行を本文に追加します。同じ条件の認識結果はファイルを閉じるまで再利用します。"><input id="withOCR" type="checkbox">画像内の文字も OCR</label>
        <label id="modelOption" hidden title="手動認識したページにはその範囲と訂正を使います。この設定は下書きのないページに適用します。">認識モデル<select id="exportModel"></select></label>
        <div class="row" id="imagesOption" hidden><label title="本文中の写真・図は、青い枠をクリックして除外・復帰できます。"><input type="checkbox" id="withImages">画像も書き出す</label><span class="spring"></span><span id="artSummary" class="note" role="status"></span></div>
        <label id="imageModeOption" hidden>画像の範囲<select id="imageMode"><option value="figures">本文中の写真・図</option><option value="pages">ページ全体</option></select></label>
        <label id="dpiOption" hidden>出力解像度<select id="exportDpi"><option>96 dpi</option><option selected>150 dpi</option><option>200 dpi</option><option>240 dpi</option><option>300 dpi</option></select></label>
        <button class="flat" data-i="compact" data-act="compress">PDF を圧縮</button>
      </div>
    </details>
    <div class="row"><h3 class="spring">対象ページ</h3><span class="note" id="rangeInfo" role="status"></span></div>
    <input id="exportRange" placeholder="空欄ですべて　例  1-3,5" aria-label="書き出すページ" aria-describedby="rangeInfo">
    <div class="even"><button data-act="exportCurrent">現在</button><button data-act="exportSelected">選択</button><button data-act="exportAll">すべて</button></div>
    <div class="spring"></div>
    <div id="convertFooter"><button class="primary" data-act="writeExport">HTML に書き出し…</button></div>
  `;
  for(const [key,[type,name,hint]] of Object.entries(presets)){
    const b=button('');b.dataset.format=key;
    b.title=name+'　'+hint;
    b.setAttribute('aria-label',type+' '+name+' '+hint);
    const chip=el('b','formatBadge',type);chip.style.background=formats[key][1];
    const detail=el('span','presetText');
    detail.append(el('strong','',name),el('span','note',hint));
    const check=el('span','presetCheck');check.innerHTML=icon('check');
    b.append(chip,detail,check);b.onclick=()=>chooseFormat(key);$('formats').append(b);
  }
  for(const [key,[name,color,hint]] of Object.entries(formats)){
    const b=button('');b.dataset.format=key;b.title=hint;
    const chip=el('b','formatBadge',key.toUpperCase());chip.style.background=color;
    b.append(chip,el('span','',name));b.onclick=()=>chooseFormat(key,true);$('simpleFormats').append(b);
  }
  $('exportRange').oninput=()=>{artwork.fixedRange=true;refreshArtwork()};
  $('exportModel').innerHTML=$('model').innerHTML;
  for(const id of ['withOCR','withImages','imageMode'])$(id).onchange=refreshExport;
  $('print').innerHTML=`
    <div id="printOptions">
    <h2>印刷プレビュー</h2>
    <h3>プリンター</h3>
    <select id="printer" aria-label="プリンター"></select>
    <div id="printerInfo" class="note"></div>
    <hr><h3>印刷方法</h3>
    <select id="printMode" aria-label="印刷方法">
      <option value="single">片面</option><option value="long">両面・長辺とじ</option><option value="short">両面・短辺とじ</option><option value="booklet" selected>小冊子・中央で折る</option>
    </select>
    <div class="even" id="bindOptions"><button data-act="leftBind">左とじ</button><button data-act="rightBind">右とじ</button></div>
    <div class="even"><button data-act="mono">白黒</button><button data-act="color">カラー</button></div>
    <label>用紙　A4<select id="orientation"><option value="auto">向きを自動判定</option><option value="portrait">縦</option><option value="landscape">横</option></select></label>
    <label>拡大縮小<select id="paperScale"><option value="fit">用紙に合わせる</option><option value="shrink">大きいページだけ縮小</option></select></label>
    <div class="fields">
      <label>余白<input type="number" id="margin" value="5" min="0" max="25">mm</label>
      <label>部数<input type="number" id="copies" value="1" min="1" max="99">部</label>
    </div>
    <hr><h3>印刷するページ</h3>
    <input id="printRange" aria-label="印刷するページ" placeholder="すべて　例  1-3,5">
    <div class="even"><button data-act="printCurrent">現在</button><button data-act="printSelected">選択</button><button data-act="printAll">すべて</button></div>
    <div class="spring"></div>
    <div id="printSummary" class="info"></div>
    <div class="note" id="printHint">プリンター側で小冊子の設定を重ねないでください。</div>
    </div>
    <button class="primary" data-i="print" data-act="printNow" disabled>印刷…</button>
  `;
  for(const input of all('input,select',$('print'))){
    input.onchange=()=>run(replan);
    if(input.tagName!=='INPUT')continue;
    input.oninput=()=>{
      if(printUncommitted)return;
      printUncommitted=true;
      invalidatePrintPlan('入力中です。Enter でプレビューを更新します。');
    };
    // A reverted value may fire input followed by blur without change.
    input.onblur=()=>{if(printUncommitted)run(replan)};
    input.onkeydown=e=>{
      if(e.key!=='Enter'||e.isComposing||e.keyCode===229)return;
      e.preventDefault();input.blur();
    };
  }
}

// Only geometry and excluded indices are kept in the UI. Export recomputes
// the same ordered boxes in the worker, never accepting crop data from JS.
const artwork={page:0,boxes:[],omit:new Map(),ticket:0,lookup:null,fixedRange:false};
function resetArtwork(){
  artwork.ticket++;artwork.page=0;artwork.boxes=[];artwork.omit.clear();artwork.lookup=null;artwork.fixedRange=false;
  if($('artSummary'))$('artSummary').textContent='';
  if($('rangeInfo'))$('rangeInfo').textContent='';
  if($('exportRange')){$('exportRange').value='';$('exportRange').removeAttribute('aria-invalid')}
}
function previewFigures(){
  return state.mode==='convert'&&usable()&&simpleOutput&&exportOptions().images==='figures';
}
async function refreshArtwork(){
  const ticket=++artwork.ticket;
  if(state.mode!=='convert'||!usable())return;
  const note=$('artSummary'),page=state.page;
  note.textContent='';
  const input=$('exportRange');
  let pages;
  try{
    pages=parsePages(input.value);
  }catch{
    input.setAttribute('aria-invalid','true');
    $('rangeInfo').textContent='範囲を確認（1～'+total()+'）';
    off('writeExport',true);artwork.page=0;drawLayers();return;
  }
  input.removeAttribute('aria-invalid');
  $('rangeInfo').textContent=pages.length===total()?'全 '+total()+' ページ':pages.length+' / '+total()+' ページ';
  off('writeExport',false);
  if(!previewFigures()){drawLayers();return}
  if(!pages.includes(page)){
    artwork.page=0;drawLayers();note.textContent='このページは対象外';return;
  }
  if(artwork.page!==page){
    artwork.page=0;artwork.boxes=[];drawLayers();
    note.textContent='図を確認中…';
    // Editing the range or switching formats while detection is running
    // must not enqueue another native scan of the same page.
    if(artwork.lookup?.page!==page)artwork.lookup={page,job:pageData('figureBoxes',{page})};
    const lookup=artwork.lookup;
    try{
      const result=await lookup.job;
      if(ticket!==artwork.ticket||!previewFigures()||page!==state.page)return;
      artwork.page=page;artwork.boxes=result.boxes;
    }catch(e){
      if(artwork.lookup===lookup)artwork.lookup=null;
      if(ticket===artwork.ticket){note.textContent='抽出できません';toast(e.message)}
      return;
    }
  }
  drawLayers();
}
function drawArtwork(area){
  if(!previewFigures()||artwork.page!==state.page)return;
  const omitted=artwork.omit.get(state.page)||new Set();
  const count=artwork.boxes.length;
  $('artSummary').textContent=count?'このページ '+(count-omitted.size)+' / '+count+' 枚':'写真・図なし';
  const [w,h]=points(),sx=area.clientWidth/w,sy=area.clientHeight/h;
  let number=0;
  for(const [i,box]of artwork.boxes.entries()){
    const b=el('button','artBox');
    place(b,box);
    const use=!omitted.has(i);
    if(use)b.dataset.number=++number;
    b.classList.toggle('smallArt',(box[3]-box[1])*sy<28&&box[0]*sx>24);
    b.setAttribute('aria-pressed',String(use));
    b.title=use?'画像 '+number+' を書き出しから外す':'この画像を書き出しに戻す';
    b.setAttribute('aria-label',b.title);
    b.onclick=()=>{
      if(state.cmd||ignoreClick)return;
      if(use)omitted.add(i);else omitted.delete(i);
      if(omitted.size)artwork.omit.set(state.page,omitted);else artwork.omit.delete(state.page);
      drawLayers();
      layer()?.querySelectorAll('.artBox')[i]?.focus({preventScroll:true});
    };
    area.append(b);
  }
}
function exportOptions(){
  if(!simpleOutput){
    // The OCR preset follows the OCR tool, including its in-memory draft.
    // In particular it must never turn into a ZIP after a simple export.
    return {layout:format==='txt'?undefined:'preserve',withOCR:format==='txt',exportModel:model(),dpi:150};
  }
  const image=format==='png'||format==='jpg';
  const layout=format==='pptx'?'faithful':undefined;
  return {
    image,layout,withOCR:!image&&$('withOCR').checked,exportModel:$('exportModel').value,
    images:!image&&!layout&&$('withImages').checked?$('imageMode').value:undefined,
    dpi:parseInt($('exportDpi').value)
  };
}
function resetExport(){
  format='html';simpleOutput=false;
  $('simpleExport').open=false;
  $('convert').scrollTop=0;
  $('withImages').checked=$('withOCR').checked=false;
  $('exportModel').value=model();
  $('imageMode').value='figures';$('exportDpi').value='150 dpi';
}
function chooseFormat(key,simple=!Object.hasOwn(presets,key)){
  format=key;simpleOutput=simple;
  $('simpleExport').open=simple;
  return refreshExport();
}
function refreshExport(){
  for(const b of all('#convert button[data-format]')){
    const chosen=b.dataset.format===format&&(b.parentElement.id==='simpleFormats')===simpleOutput;
    b.classList.toggle('on',chosen);b.setAttribute('aria-pressed',chosen);
  }
  const {layout,images,image,withOCR}=exportOptions();
  const [name,,note]=formats[format];
  const delivery={docx:'各ページの本文の後に画像を挿入します。',xlsx:'「画像」シートにページ番号と画像を並べます。',html:'本文と画像を 1 つの HTML に埋め込みます。',md:'Markdown と画像を ZIP にまとめます。',txt:'テキストと画像を ZIP にまとめます。'};
  $('simpleExport').classList.toggle('active',simpleOutput);
  const extras=[images?'画像':'',withOCR?'OCR':''].filter(Boolean).join('・');
  $('simpleSummary').textContent=simpleOutput?format.toUpperCase()+' '+name+(extras?' / '+extras:''):'Word、Excel、画像など';
  $('formatNote').hidden=!simpleOutput;
  $('formatNote').textContent=images?delivery[format]+(images==='figures'?' 青い枠をクリックして除外・復帰できます。':''):note;
  $('ocrOption').hidden=!simpleOutput||image;
  $('modelOption').hidden=!simpleOutput||!withOCR;
  $('imagesOption').hidden=!simpleOutput||image||!!layout;
  $('imageModeOption').hidden=!images;
  $('dpiOption').hidden=!simpleOutput||!(layout||image||images);
  const zip=images&&['txt','md'].includes(format);
  findButton('writeExport').textContent=(zip?'ZIP':format.toUpperCase())+' に書き出し…';
  return refreshArtwork();
}
function setExportRange(spec){artwork.fixedRange=true;$('exportRange').value=spec;return refreshArtwork()}
function updateExportRange(){
  // Inspecting another page must not silently widen a chosen export to
  // the whole document. Multi-selection follows the rail until overridden.
  if(!artwork.fixedRange&&state.pages.size>1)$('exportRange').value=pageSpec(sortedSelection());
  return refreshArtwork();
}
function startConvert(){
  if(!artwork.fixedRange)$('exportRange').value=pageSpec(state.pages.size>1?sortedSelection():allPages());
  refreshExport();
}
async function exportOCRRows(page,exportModel){
  // A reviewed page keeps its scope, corrections and orientation.
  // The export model is only a default for unreviewed pages.
  const draft=!ocr.applied&&ocr.pages.get(page);
  const result=draft||await readOCR(recognitionOptions(page,exportModel));
  if(result.coverageError)throw new Error(page+' ページの既存文字を確認できません。'+result.coverageError);
  const rows=draft?draft.lines:result.lines.map((l,index)=>({...l,index}));
  return {rows:rows.filter(canAddOCR),reused:!!draft||result.cached};
}
async function writeExport(){
  if(!editable())return;
  const pages=parsePages($('exportRange').value),fmt=format,recognized={};
  const {image,layout,withOCR,exportModel,images,dpi}=exportOptions();
  const fixed=!!layout;
  const exportText=(rows,page)=>{
    if(!fixed)return linesText(rows);
    const [w,h]=points(page);
    return rows.map(({text,bbox})=>({text,bbox:bbox.map((v,j)=>clamp(v,0,j%2?h:w))}))
      .filter(({bbox:[x,y,r,b]})=>r-x>.21&&b-y>.21);
  };
  let reused=0;
  const label=layout==='faithful'?'原稿忠実':fixed?'レイアウト保持':image?'画像':images?'本文と画像':'本文';
  const data={format:fmt,pages,images,layout,dpi,suggestion:stem()+'_'+label};
  if(images==='figures'){
    data.omitFigures=Object.fromEntries([...artwork.omit].filter(([n])=>pages.includes(n)).map(([n,set])=>[n,[...set].sort((a,b)=>a-b)]));
  }
  const result=await busy('保存先を選択してください…',async task=>{
    const ticket=await request('prepareExport',data);
    if(ticket==null)return;
    let completed=false;
    try{
      if(withOCR){
        $('cancel').hidden=false;
        for(const [i,n] of pages.entries()){
          if(task.cancel)return;
          busyInfo('書き出し用OCR　'+(i+1)+' / '+pages.length+'（原稿 '+n+' ページ）');
          const result=await exportOCRRows(n,exportModel);
          if(result.reused)reused++;
          recognized[n]=exportText(result.rows,n);
        }
      }
      if(task.cancel)return;
      $('cancel').hidden=true;
      busyInfo('書き出しています…');
      const output=await request('export',{ticket,recognized});
      completed=true;
      return output;
    }finally{
      if(!completed)await native('cancelExport',{ticket}).catch(()=>{});
    }
  });
  if(!result)return;
  const report=result.report,summary=['書き出しました　'+result.output.name];
  if(report.layout){
    const stats=fmt==='pptx'?'編集できる本文 '+report.separate+' 行　':'';
    summary.push(label+'　'+pages.length+' ページ'+(layout==='faithful'?'':'\n'+stats+'図 '+report.images+' 点'));
  }
  if(images)summary.push('画像 '+report.images+' 枚');
  if(reused)summary.push('OCR 結果を '+reused+' ページ再利用');
  if(report.empty?.length)summary.push('本文なし　'+pageSpec(report.empty).slice(0,75));
  if(report.noFigures?.length)summary.push('写真・図なし　'+pageSpec(report.noFigures).slice(0,75)+'\n紙面を残すには「ページ全体」を選択してください。');
  toast(summary.join('\n'),5200);
  return result;
}
let rightBind=false,color=false;
function printSettings(){
  return {
    mode:$('printMode').value,right:rightBind,color,
    orientation:$('orientation').value,scale:$('paperScale').value,
    range:$('printRange').value,copies:$('copies').valueAsNumber,margin:$('margin').valueAsNumber
  };
}
function invalidatePrintPlan(message){
  // Both a pending native plan and the rendering of a previously accepted
  // plan must lose authority as soon as the first setting is edited.
  printTicket++;previewTicket++;printPlan=null;face=0;
  off('printNow',true);off('prevFace',true);off('nextFace',true);
  $('printSummary').textContent=message;
  $('paper').replaceChildren();$('paper').hidden=true;$('faceNo').textContent='—';
}
async function startPrint(){
  const epoch=state.epoch,lookup=++printerTicket;
  printUncommitted=false;
  invalidatePrintPlan('プリンターを確認しています…');
  $('printer').replaceChildren();
  $('printRange').value=state.pages.size>1?pageSpec(sortedSelection()):'';
  $('printRange').placeholder=printOnly()?'すべて　例  3,1-2（指定順）':'すべて　例  1-3,5';
  $('printerInfo').textContent='プリンターを確認しています…';
  $('printerInfo').classList.remove('unavailable');
  $('printer').disabled=true;
  let queue;
  try{queue=await native('printers')}
  catch(e){
    if(lookup!==printerTicket||state.epoch!==epoch||state.mode!=='print')return;
    toast(e.message);queue={names:[],default:''};
  }
  if(lookup!==printerTicket||state.epoch!==epoch||state.mode!=='print')return;
  $('printer').disabled=!queue.names.length;
  if(printOnly()&&!queue.default)$('printer').add(new Option(queue.names.length?'実機プリンターを選択':'使用できる実機がありません','',true,true));
  for(const name of queue.names)$('printer').add(new Option(name,name,false,name===queue.default));
  if(!printUncommitted)await replan();
}
async function replan(){
  if(state.mode!=='print'||!usable()||state.cmd)return;
  printUncommitted=false;
  invalidatePrintPlan('プレビューを更新しています…');
  const ticket=printTicket;
  const book=$('printMode').value==='booklet';
  const orientation=$('orientation');
  if(book&&!orientation.disabled){orientation.dataset.previous=orientation.value;orientation.value='landscape'}
  if(!book&&orientation.disabled)orientation.value=orientation.dataset.previous||'auto';
  const opts=printSettings();
  $('bindOptions').hidden=!book;$('orientation').disabled=book;
  $('printHint').hidden=!book;
  on('leftBind',!rightBind);on('rightBind',rightBind);on('mono',!color);on('color',color);
  const restricted=printOnly(),pdf=!restricted&&$('printer').value==='Microsoft Print to PDF';
  $('printerInfo').classList.toggle('unavailable',restricted&&$('printer').disabled);
  $('printerInfo').textContent=restricted?($('printer').disabled?'プレビューのみ利用できます。':'実機への印刷のみ利用できます。'):
    !$('printer').value?'プリンターが見つかりません。':pdf?'面付けした紙面を別の PDF として保存します。':'印刷の前に確認画面が開きます。';
  findButton('printNow').lastChild.textContent=pdf?'印刷用 PDF を保存…':'印刷…';
  try{
    if(!Number.isInteger(opts.copies)||opts.copies<1||opts.copies>99)throw new Error('部数は 1～99 の整数で指定してください。');
    if(!Number.isInteger(opts.margin)||opts.margin<0||opts.margin>25)throw new Error('余白は 0～25 mm の整数で指定してください。');
    const result=await request('plan',{options:opts});
    if(ticket!==printTicket||state.mode!=='print')return;
    printPlan=result.plan;
    if(!printPlan?.faces.length)throw new Error('印刷するページを指定してください。');
    // Start on the sheet containing the active page so a new note or
    // layout change can be checked even on the back of a booklet.
    face=restricted?Math.max(0,printPlan.faces.findIndex(side=>side.includes(state.page))):0;
    $('printSummary').textContent=result.summary;
    await drawPrint();
  }catch(e){
    if(ticket!==printTicket||state.mode!=='print')return;
    invalidatePrintPlan(e.message);
  }
}
async function drawPrint(){
  const plan=printPlan;
  if(!plan?.faces[face]||state.mode!=='print')return;
  const page=$('paper'),view=$('printView');
  const ticket=++previewTicket;
  const current=()=>ticket===previewTicket&&plan===printPlan&&state.mode==='print';
  off('printNow',true);
  const side=plan.faces[face],paper=plan.paper;
  const factor=Math.min((view.clientWidth-44)/paper.w,(view.clientHeight-95)/paper.h);
  page.hidden=false;page.style.width=px(paper.w*factor);page.style.height=px(paper.h*factor);
  page.classList.toggle('fold',side.length===2);
  page.replaceChildren();
  $('faceNo').textContent=(face+1)+' / '+plan.faces.length+' 面　'+side.map(n=>n||'白紙').join(' ｜ ');
  off('prevFace',face===0);off('nextFace',face+1===plan.faces.length);
  await Promise.all(side.map(async(n,slot)=>{
    if(!n)return;
    const p=plan.placements[n-1],img=new Image();img.alt='';
    Object.assign(img.style,{left:px((p.x+slot*paper.w/2)*factor),top:px(p.y*factor),width:px(p.w*factor),height:px(p.h*factor)});
    page.append(img);
    await displayRaster(n,Math.max(p.w,p.h)*factor*1.5,plan.opts.color,img,current);
  }));
  if(current())off('printNow',printUncommitted||$('printer').disabled||!$('printer').value);
}
function stepFace(by){
  if(state.mode!=='print'||!printPlan?.faces.length)return;
  const next=clamp(face+by,0,printPlan.faces.length-1);
  if(next===face)return;
  face=next;return drawPrint();
}
function printRange(value){$('printRange').value=value;return replan()}
async function printNow(){
  if(!printPlan||printUncommitted||findButton('printNow').disabled||state.mode!=='print')return;
  const queue=$('printer').value;
  if(printOnly())return finishPrintJob({queue,options:printPlan.opts});
  const data={queue,options:printPlan.opts,suggestion:stem()+'_印刷'};
  const result=await busy('印刷を準備しています…',()=>request('print',data),'print');
  if(result)toast(queue==='Microsoft Print to PDF'?'印刷用 PDF を保存しました。':'プリンターに送信しました。');
}
Object.assign(actions,{
  exportCurrent:()=>setExportRange(state.page),
  exportSelected:()=>setExportRange(pageSpec(sortedSelection())),
  exportAll:()=>setExportRange(pageSpec(allPages())),
  writeExport,compress:async()=>{const before=state.doc.bytes;if(await mutate('compress'))toast('圧縮しました　'+readable(before)+' → '+readable(state.doc.bytes))},
  leftBind:()=>{rightBind=false;return replan()},rightBind:()=>{rightBind=true;return replan()},
  mono:()=>{color=false;return replan()},color:()=>{color=true;return replan()},
  printCurrent:()=>printRange(state.page),printSelected:()=>printRange(pageSpec(sortedSelection())),printAll:()=>printRange(''),
  prevFace:()=>stepFace(-1),nextFace:()=>stepFace(1),printNow
});
