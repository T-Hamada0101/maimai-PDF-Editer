// Editing tools. Object bounds are display points from the top left.
const edit={items:[],item:null,action:'change',box:null,changed:false,images:null,loading:null,visibleOnly:false};
function resetEdit(){
  // A page or mode change can occur before the user releases the mouse.
  if(dragging?.kind==='edit')dragging=null;
  edit.items=[];edit.item=null;edit.box=null;edit.changed=false;edit.styleChanged=false;
  edit.images=null;edit.loading=null;
  edit.text=null;edit.list=null;edit.overlay=null;
  resetPictureModes();
  edit.note=state.mode==='text'&&noteOnly();
  edit.action=state.mode==='image'?'move':edit.note?'add':'change';
  if($('objectText'))$('objectText').value='';
  for(const field of all('#imageGeometry input,#textGeometry input'))field.value='';
  for(const list of [$('textList'),$('imageList')]){
    if(!list)continue;
    list.onscroll=null;list.onkeydown=null;list.replaceChildren();
  }
}
const editModified=()=>edit.changed;
async function confirmEditLoss(){
  if(!edit.changed)return true;
  return !!await promptUser('反映前の編集があります','入力中の文字や指定した範囲を破棄しますか？',['キャンセル','破棄する']);
}
function initEdit(){
  $('pages').innerHTML=`
    <h2>ページ編集</h2>
    <button class="flat" data-act="pageGrid" data-i="file">1 ページずつ表示</button>
    <h3 id="pageCount">対象ページ</h3>
    <div class="row"><input id="pageRange" aria-label="対象ページ" placeholder="1-3,5"><button data-act="setPages">選択</button><button data-act="selectAll">すべて</button></div>
    <div class="even"><button data-i="left" data-act="rotateLeft">左回転</button><button data-i="right" data-act="rotateRight">右回転</button></div>
    <div class="even"><button data-i="convert" data-act="extract">抽出</button><button data-i="trash" data-act="deletePages" class="danger">削除</button></div>
    <hr>
    <details><summary>ページを分割</summary>
      <div class="row"><select id="direction" aria-label="分割方向"><option value="lr">左右に分割</option><option value="tb">上下に分割</option></select>
      <label><input type="checkbox" id="reverse">逆順にする</label></div>
      <div class="row"><label>分割位置<input type="number" id="division" value="50" min="5" max="95">%</label><button data-act="split" data-i="split">分割する</button></div>
      <div class="note">表示範囲で分割します。範囲外の情報は PDF 内に残ります。</div>
    </details>
    <details><summary>ページをトリミング</summary>
      <div class="note">切り取る幅を mm で指定します。元の内容は削除されません。</div>
      <div class="fields" id="cropInputs"></div>
      <button data-i="crop" data-act="crop">トリミングを反映</button>
    </details>
    <hr><h3>並べ替え</h3>
    <div class="even"><button data-i="back" data-act="moveBack">前へ</button><button data-i="next" data-act="moveAhead">後ろへ</button></div>
    <div class="row"><input type="number" min="1" id="moveTo" aria-label="移動先"><button data-act="move">ページへ移動</button></div>
    <div class="note">サムネイルのドラッグでも移動できます。</div>
    <hr><h3>ページを挿入</h3>
    <select id="insertAt" aria-label="挿入位置"><option value="after">選択ページの後</option><option value="before">選択ページの前</option><option value="first">文書の先頭</option><option value="last">文書の最後</option></select>
    <div class="row"><button data-act="insert" class="spring">PDF または画像…</button><button data-act="blank">白紙</button></div>
    <hr>
    <details><summary>ページ番号を追加</summary>
      <div class="fields"><label>開始番号<input type="number" min="0" max="99999" value="1" id="startAt"></label><label>サイズ<input type="number" min="6" max="48" value="11" id="numberSize">pt</label></div>
      <div class="row"><select id="numberPos" aria-label="ページ番号の位置"><option value="bottom">下中央</option><option value="right">右下</option><option value="left">左下</option><option value="top">上中央</option></select><button data-act="number" data-i="number">番号を追加</button></div>
    </details>
    <button data-act="booklet" data-i="book" class="flat">小冊子を印刷</button>
  `;
  for(const name of ['左','上','右','下']){
    const label=el('label','',name);
    const input=el('input');input.type='number';input.min=0;input.step=.5;input.value=0;
    label.append(input);$('cropInputs').append(label);
  }
  for(const [id,act] of [['pageRange','setPages'],['moveTo','move']]){
    $(id).onkeydown=e=>{
      if(e.key!=='Enter'||e.isComposing||e.keyCode===229||e.ctrlKey||e.altKey)return;
      e.preventDefault();dispatch(act);
    };
  }
  for(const mode of ['text','image']){
    const txt=mode==='text';
    const section=$(mode);
    const heading=el('div','row');
    heading.append(el('h2','spring',labels[mode]));
    if(txt)heading.append(button('addNote','注釈を追加','plus'));
    if(!txt)heading.append(button('addImage','画像を追加','plus'),button('drawFigure','範囲を指定','crop'));
    section.append(heading);
    if(txt)section.insertAdjacentHTML('beforeend',`
      <div class="even"><button data-act="changeText">変更</button><button data-act="addText">追加</button><button data-act="replaceMode">検索と置換</button></div>
      <div id="replaceForm" hidden>
        <h3><label for="replaceRange">対象ページ</label></h3><input id="replaceRange" placeholder="1-3,5　空欄ですべて">
        <h3><label for="replaceFrom">検索する文字</label></h3><input id="replaceFrom" maxlength="1000">
        <h3><label for="replaceTo">置換後の文字</label></h3><input id="replaceTo" placeholder="空欄にすると削除" maxlength="1000">
        <div class="info">同じ文字オブジェクト内の完全に一致する文字列を置換します。反映前に件数を確認できます。</div>
        <button class="primary" data-act="replaceAll">置換箇所を確認</button>
      </div>
    `);
    const form=el('div','editForm');form.id=mode+'Form';
    form.innerHTML='<div class="note" id="'+mode+'Hint"></div><div class="row"><h3 id="'+mode+'Count" class="spring"></h3><button data-act="copyObj" data-i="copy">コピー</button></div><div id="'+mode+'List" class="list objects"></div>';
    if(txt)form.insertAdjacentHTML('beforeend',`
      <button data-act="ocrFromText" data-i="ocr" id="quickOCR">このページを OCR で読み取る</button>
      <label id="showHidden"><input id="invisible" type="checkbox">OCR の透明文字を訂正</label>
      <h3><label for="objectText">文字</label></h3><textarea id="objectText" rows="4" maxlength="4000" spellcheck="false" aria-describedby="textHint" placeholder="変更する文字を入力"></textarea>
      <div id="textStyle"><div class="row"><label>文字色 <input type="color" id="fontColor" value="#141a22"></label><label><input type="checkbox" id="whiteBg">白い背景</label></div>
      <div class="note">日本語フォントで指定範囲に合わせます。元の文字と太さが異なることがあります。</div></div>
    `);
    else form.insertAdjacentHTML('beforeend',`
      <div class="even" id="imageRecognition">
        <button data-act="ocrFromImage" data-i="ocr" id="imageOCR" title="このページを OCR で読み取る">ページを OCR</button>
        <button data-act="ocrImageArea" id="imageAreaOCR" title="選択した画像の表示部分だけを認識">選択画像を OCR</button>
      </div>
      <div class="row" id="imageActions">
        <button data-act="moveImage" class="spring">移動・サイズ変更</button>
        <button data-act="replaceImage">置換</button>
        <button data-act="deleteImage" class="danger">削除</button>
      </div>
    `);
    if(!txt)form.insertAdjacentHTML('afterbegin',`
      <div id="pictureModes" role="group" aria-label="選択する対象">
        <button data-act="pickImages">画像<span class="modeBadge" aria-hidden="true">…</span></button>
        <button data-act="pickFigures">図・イラスト<span class="modeBadge" aria-hidden="true">…</span></button>
        <button data-act="pickObjects">全オブジェクト<span class="modeBadge" aria-hidden="true">…</span></button>
      </div>
      <label id="objectFilter" hidden>種類<select id="objectKind" aria-label="オブジェクトの種類"></select></label>
      <div class="even" id="imageScope" role="group" aria-label="画像の枠" hidden>
        <button data-act="originalBounds" title="切り抜く前の元画像の枠">元画像</button>
        <button data-act="visibleBounds" title="ページと切り抜きの範囲に合わせる">表示部分</button>
      </div>`);
    const geometry=el('div','fields');
    for(const [i,name] of ['左','上','幅','高さ'].entries()){
      const label=el('label','',name),b=el('input');b.type='number';b.min=0;b.step=.5;
      b.oninput=()=>{
        if(b.readOnly||adjustableRegion())return;
        if(!Number.isFinite(b.valueAsNumber)||i>=2&&b.valueAsNumber<=0){off('applyObj',true);return}
        updateBox(mode,i,b.valueAsNumber);
      };
      b.onchange=()=>updateBox(mode,i,b.valueAsNumber);
      b.onkeydown=e=>{
        if(e.key!=='Enter'||e.isComposing||e.keyCode===229)return;
        if(!e.ctrlKey||!Number.isFinite(b.valueAsNumber)||i>=2&&b.valueAsNumber<=0)e.preventDefault();
        b.blur();
      };
      label.append(b,' pt');geometry.append(label);
    }
    geometry.id=mode+'Geometry';
    const row=el('div','row');
    const caption=el('h3','spring','配置する範囲');
    caption.id=mode+'BoxTitle';
    row.append(caption,button('clearBox','範囲をクリア','','link'));
    const warning=el('div','note');warning.id=mode+'BoundsWarning';warning.hidden=true;
    warning.setAttribute('role','status');
    warning.textContent='範囲が用紙内に収まるように、位置とサイズを確認してください。';
    form.append(row,geometry,warning,el('div','spring'),button('applyObj','変更を反映','','primary'));
    section.append(form);
    const list=$(mode+'List');
    list.setAttribute('role','group');list.setAttribute('aria-labelledby',mode+'Count');
    list.title='↑ ↓ で選択　Home で先頭　End で末尾';
  }
  $('objectKind').onchange=()=>changeObjectFilter($('objectKind').value);
  const resize=tab.resize=new ResizeObserver(entries=>{
    if(!active())return;
    for(const {target} of entries){
      const view=target.id==='ocrTable'?ocr.view:edit.list;
      if(view?.element===target)view.resize();
    }
  });
  for(const id of ['imageList','textList','ocrTable'])resize.observe($(id));
  $('invisible').onchange=()=>run(async()=>{
    if(!await confirmEditLoss()){$('invisible').checked=!$('invisible').checked;return}
    resetEdit();editTools();drawLayers();
  });
  for(const id of ['objectText','whiteBg','fontColor'])$(id).oninput=()=>{
    if(id!=='objectText')edit.styleChanged=true;
    updateEditChanged();
    updateObjectApply();refreshEditLayer();
  };
}
function updateEditChanged(){
  const before=edit.changed;
  const text=state.mode==='text'&&(edit.styleChanged||$('objectText').value!==(edit.item?.text||''));
  const moved=edit.box?.some((v,i)=>!edit.item||Math.abs(v-edit.item.bbox[i])>1e-6);
  edit.changed=!regionMode()&&!!(text||moved);
  if(before!==edit.changed)updateTabLabel(tab);
}

function pageTools(){
  const ns=sortedSelection();
  $('pageCount').textContent='対象ページ　（'+ns.length+' 件）';
  $('gridCount').textContent=ns.length+' 件選択　全 '+total()+' ページ';
  if(document.activeElement!==$('pageRange'))$('pageRange').value=pageSpec(ns);
  if(document.activeElement!==$('moveTo'))$('moveTo').value=ns[0];
  $('moveTo').max=total()-ns.length+1;
  off('deletePages',ns.length===total());off('moveBack',ns[0]===1);off('moveAhead',ns.at(-1)===total());
  const toggle=findButton('pageGrid');
  if(toggle.dataset.grid!==String(state.grid)){
    toggle.dataset.grid=state.grid;
    toggle.innerHTML=icon(state.grid?'file':'pages')+(state.grid?'1 ページずつ表示':'一覧で表示');
  }
}
async function setPages(pages){
  state.pages=new Set(pages);state.anchor=pages[0];setCurrentPage(pages[0]);
  layout();await render();
}
async function pageEdit(action,opts={},page=state.page){
  return mutate('pages',{action,pages:sortedSelection(),...opts},page);
}
async function movePages(at){
  const count=state.pages.size;
  at=Number(at);
  if(!Number.isInteger(at)||at<1||at>total()-count+1)throw new Error('移動先を 1～'+(total()-count+1)+' で指定してください。');
  if(await pageEdit('move',{at},at))await setPages(Array.from({length:count},(_,i)=>at+i));
}
function insertPage(action){
  const ns=sortedSelection();
  const at=({first:0,last:total(),before:ns[0]-1,after:ns.at(-1)})[$('insertAt').value];
  return pageEdit(action,{at},at+1);
}
async function numberPages(){
  const first=$('startAt').valueAsNumber,h=$('numberSize').valueAsNumber,position=$('numberPos').value;
  if(!Number.isInteger(first)||first<0||first>99999||!(h>=6&&h<=48))throw new Error('開始番号と文字サイズを確認してください。');
  const lines=sortedSelection().map((page,i)=>{
    const text=String(first+i);
    const [w,H]=points(page),width=text.length*h*.64;
    const x=position==='left'?20:position==='right'?w-width-20:(w-width)/2;
    const y=position==='top'?16:H-16-h;
    return {page,text,bbox:[x,y,x+width,y+h],visible:true};
  });
  await mutate('overlay',{lines});
}
Object.assign(actions,{
  pageGrid:()=>{state.grid=!state.grid;layout();return render()},
  setPages:()=>setPages(parsePages($('pageRange').value)),selectAll:()=>setPages(allPages()),
  rotateLeft:()=>pageEdit('rotate',{angle:-90}),rotateRight:()=>pageEdit('rotate',{angle:90}),
  moveBack:()=>movePages(sortedSelection()[0]-1),moveAhead:()=>movePages(sortedSelection()[0]+1),move:()=>movePages($('moveTo').value),
  insert:()=>insertPage('insert'),blank:()=>insertPage('blank'),
  deletePages:async()=>{
    const ns=sortedSelection();
    if(await promptUser('ページを削除しますか？','対象ページ　'+pageSpec(ns)+'\n元の PDF は変更されません。',['キャンセル','削除']))await pageEdit('delete',{},ns[0]);
  },
  extract:async()=>{
    const result=await busy('ページを抽出しています…',()=>request('pages',{action:'extract',pages:sortedSelection(),suggestion:stem()+'_抽出'}));
    if(result)toast('抽出しました　'+result.name);
  },
  crop:()=>{
    const margins=all('input',$('cropInputs')).map(i=>i.valueAsNumber*mm);
    if(margins.some(v=>!(v>=0))||!margins.some(v=>v>0))throw new Error('切り取る幅を指定してください。切り取らない辺は 0 にします。');
    return pageEdit('crop',{margins});
  },
  split:()=>{
    const fraction=$('division').valueAsNumber/100;
    if(!(fraction>=.05&&fraction<=.95))throw new Error('分割位置は 5～95% で指定してください。');
    return pageEdit('split',{vertical:$('direction').value==='lr',reverse:$('reverse').checked,fraction},sortedSelection()[0]);
  },
  number:numberPages,booklet:()=>{ $('printMode').value='booklet';return changeMode('print')}
});
function itemInfo(row){
  const [x,y,a,b]=row.bbox;
  const unit=v=>v>0&&v<.01?'<0.01':v<10?Number(v.toFixed(2)):Math.round(v);
  return unit(a-x)+' × '+unit(b-y)+' pt';
}
function textOnPage([l,t,r,b],[w,h]){
  return l<w&&t<h&&r>0&&b>0;
}
function textItems(){
  const source=state.content?.objects,hidden=$('invisible').checked;
  if(edit.note||!source)return [];
  if(edit.text?.source!==source||edit.text.hidden!==hidden){
    edit.text={source,hidden,anyHidden:source.some(o=>o.hidden),
      items:source.filter(o=>o.kind==='text'&&o.hidden===hidden)};
  }
  return edit.text.items;
}

// A selection only changes the old and new rows. Mount a new list when
// the underlying objects change (page, scope, kind, hidden text).
function showEditList(list,items,txt,pageSize,initial){
  if(!items.length){
    edit.list=null;list.onscroll=null;list.onkeydown=null;
    list.replaceChildren(el('div','empty',txt?(state.content?'対象の文字がありません。':'文字を読み込んでいます…'):!edit.images?'対象を検出しています…':
      figureMode()?'図の候補がありません。「範囲を指定」で囲めます。':objectMode()?'対象のオブジェクトがありません。「範囲を指定」で囲めます。':
      edit.images.all.length?'表示範囲内に画像がありません。':'このページに埋め込み画像はありません。'));
    return;
  }
  function selectButton(b,active,tabStop){
    if(!b)return;
    b.classList.toggle('selected',active);
    b.setAttribute('aria-pressed',String(active));b.tabIndex=tabStop?0:-1;
  }
  const fresh=edit.list?.items!==items;
  if(fresh){
    function activate(row){
      run(async()=>{
        await selectObj(row);
        const view=edit.list;
        if(view?.items===items)view.reveal(Math.max(0,view.selected))?.focus({preventScroll:true});
      });
    }
    function makeRow(row,i){
      const b=button('','','','item');
      const name=txt?(row.text||'文字　'+itemInfo(row)):pictureTitle(row);
      const tag=txt?(!textOnPage(row.bbox,pageSize)?'表示外':row.hidden?'透明':''):pictureTag(row);
      b.append(el('span','',String(i+1)),el('span','',name),el('span','',tag));
      selectButton(b,edit.item===row,edit.item===row||!edit.item&&i===0);
      b.title=name;
      if(objectMode())b.style.setProperty('--kind',objectColors[row.kind]);
      if(txt){
        const preview=flag=>edit.overlay?.marks.get(row)?.classList.toggle('preview',flag);
        b.onpointerenter=b.onfocus=()=>preview(true);
        b.onpointerleave=b.onblur=()=>preview(false);
        b.ondblclick=()=>{if(edit.item===row){$('objectText').focus();$('objectText').select()}};
      }
      b.onclick=()=>activate(row);
      return b;
    }
    edit.list={items,selected:-1,...mountRows(list,items,makeRow,objectMode()||items.length>80)};
    list.onkeydown=e=>{
      const at=Number(e.target.closest('.item')?.dataset.index);
      if(!Number.isInteger(at))return;
      if(e.key==='Enter'&&txt&&items[at]===edit.item&&!e.ctrlKey&&!e.isComposing&&e.keyCode!==229){
        e.preventDefault();$('objectText').focus();$('objectText').select();return;
      }
      const target=listTarget(e,list,at,items.length);
      if(target!==undefined)activate(items[target]);
    };
  }
  const view=edit.list,index=items.indexOf(edit.item);
  if(!fresh&&index===view.selected){view.resize();return}
  if(!fresh)selectButton(view.rows.get(Math.max(0,view.selected)),false,false);
  view.selected=index;
  const active=view.reveal(Math.max(0,index),initial);
  selectButton(active,index>=0,true);
}
// Position the selection number in the nearest clear space. The page may
// be rotated, but the number should always read upright on screen.
function textNumber(node,[l,t,r,b],number,scale,[w,h]){
  const angle=visibleAngle(state.page);
  const width=13+String(number).length*7,height=17;
  const [dx,dy]=(angle%180?[height,width]:[width,height]).map(n=>n/(2*scale));
  const gap=9/scale,cx=(l+r)/2,cy=(t+b)/2;
  const positions=[[l-gap-dx,cy],[r+gap+dx,cy],[cx,t-gap-dy],[cx,b+gap+dy]];
  const pad=2/scale;
  for(const [x,y] of positions){
    if(x-dx<pad||x+dx>w-pad||y-dy<pad||y+dy>h-pad)continue;
    if(edit.items.some(o=>{
      const [a,c,u,v]=o.bbox;
      return a<x+dx+pad&&u>x-dx-pad&&c<y+dy+pad&&v>y-dy-pad;
    }))continue;
    const label=el('span','textNumber',String(number));
    Object.assign(label.style,{width:px(width),height:px(height),left:px((x-l)*scale),top:px((y-t)*scale),
      transform:'translate(-50%,-50%) rotate('+(-angle)+'deg)'});
    node.append(label);return;
  }
}
function editTools(){
  const mode=state.mode;
  if(!['text','image'].includes(mode))return;
  const txt=mode==='text',adding=edit.action==='add',searching=edit.action==='replaceAll';
  if(txt){
    findButton('addNote').hidden=!printOnly()||!state.doc.rights.annotate||noteOnly();
    findButton('changeText').parentElement.hidden=noteOnly();
    findButton('replaceMode').hidden=printOnly()&&!state.doc.extract;
    on('changeText',edit.action==='change');on('addText',adding&&!edit.note);on('addNote',edit.note);on('replaceMode',searching);
    $('textCount').parentElement.hidden=edit.note;$('textList').hidden=edit.note;
    $('objectText').placeholder=edit.note?'印刷する注釈を入力':adding?'追加する文字を入力':printOnly()&&!state.doc.extract?'置き換える文字を入力':'変更する文字を入力';
    $('replaceForm').hidden=!searching;$('textForm').hidden=searching;
    if(searching)return;
  }
  const items=edit.items=txt?textItems():imageItems();
  const manual=manualRegion();
  const pageSize=txt&&state.doc?points():null;
  const initial=!edit.item&&!adding&&!manual&&items.length>0;
  if(initial){
    edit.item=items.find(row=>txt?textOnPage(row.bbox,pageSize):row.visible)||items[0];
    edit.box=edit.item.bbox.slice();
    if(txt)$('objectText').value=edit.item.text;
  }
  const locked=!!edit.item?.locked;
  $(mode+'Hint').textContent=edit.note?'紙面をドラッグして注釈を入れる範囲を囲み、文字を入力してください。':
    adding?'紙面をドラッグして配置範囲を指定します。':
    txt&&printOnly()&&!state.doc.extract?'コピーが制限されています。青い枠を選び、置き換える文字を入力してください。':
    txt&&edit.item&&!textOnPage(edit.item.bbox,pageSize)?'この文字はページの表示範囲外にあります。':
    txt?'青い枠または一覧から変更する文字を選択します。':
    manual?'紙面をドラッグして範囲を囲みます。枠と四隅で調整し、Esc で範囲指定を終了します。':
    figureMode()?'線画と周囲の文字をまとめた候補です。枠を動かし、四隅で範囲を調整できます。':
    objectMode()&&edit.item&&!edit.item.visible?'表示外または透明のオブジェクトです。位置とサイズのみ確認できます。':
    objectMode()?'重なった枠はクリックで順に選択できます。コピーと OCR は枠内の紙面が対象です。':
    !edit.images?'埋め込み画像を探しています…':
    !items.length?(edit.images.all.length?'「元画像」で表示外の配置も確認できます。':printOnly()?'「追加」で画像を配置できます。':'線画や図を選ぶには「図・イラスト」を開いてください。'):
    edit.item&&!edit.item.visible?'切り抜きで隠れた配置です。位置とサイズのみ確認できます。':
    locked&&printOnly()?'グループ内の画像は個別に変更できません。':
    locked?'グループ内の画像です。表示部分のコピーと OCR ができます。':'紫の枠をドラッグして移動し、四隅でサイズを変えます。';
  if(txt)$('textCount').textContent='編集できる文字　'+items.length+' 件';
  else pictureControls(items);
  if(txt){
    $('quickOCR').hidden=adding||!state.doc?.extract;
    $('showHidden').hidden=printOnly()||adding||!(edit.text?.anyHidden||$('invisible').checked);
    $('objectText').disabled=!adding&&!edit.item;
    $('textStyle').hidden=!!edit.item?.hidden;
    $('whiteBg').parentElement.hidden=edit.note||printOnly()&&!state.doc.extract;
    $('whiteBg').disabled=!adding||$('whiteBg').parentElement.hidden;
  }else{
    $('imageActions').hidden=regionMode()||locked||!items.some(row=>!row.locked);
    for(const [name,act]of Object.entries({addImage:'add',moveImage:'move',replaceImage:'replace',deleteImage:'delete'}))on(name,!locked&&edit.action===act);
    for(const name of ['moveImage','replaceImage','deleteImage'])off(name,locked||!items.length);
    off('addImage',!edit.images||regionMode());
  }
  const copyAllowed=txt?state.doc.extract:!state.doc.protected;
  $(mode+'Form').querySelector('[data-act=copyObj]').hidden=!copyAllowed;
  off('copyObj',!copyAllowed||(txt?!edit.item:!pickedRegion()));
  updateObjectApply();
  showEditList($(mode+'List'),items,txt,pageSize,initial);
}
function sameObjectBox(){
  return !!edit.item&&!!edit.box&&edit.box.every((v,i)=>v===edit.item.bbox[i]);
}
function updateObjectApply(){
  printStatus();
  const txt=state.mode==='text';
  if(!txt&&state.mode!=='image')return;
  const box=edit.box;
  const adjustable=adjustableRegion();
  const inputs=all('input',$(state.mode+'Geometry'));
  const dims=box?[box[0],box[1],box[2]-box[0],box[3]-box[1]]:[];
  inputs.forEach((b,i)=>{
    b.readOnly=!!edit.item?.locked&&!adjustable;
    b.disabled=edit.action==='delete'||(!edit.item&&edit.action!=='add'&&!box);
    if(document.activeElement!==b)b.value=box?Number(dims[i].toFixed(objectMode()&&!adjustable?3:1)):'';
  });
  const locked=regionMode()||!!edit.item?.locked;
  // Crop and split retain source text beyond the visible page. Only a new
  // destination must fit the page. Deletion does not place text at all.
  const [w,h]=points();
  const deleting=txt&&edit.item&&!$('objectText').value.trim();
  const outside=box&&(box[0]<-1||box[1]<-1||box[2]>w+1||box[3]>h+1);
  const invalid=box&&!locked&&!deleting&&edit.action!=='delete'&&(
    outside&&!(txt&&sameObjectBox())||dims[2]<.2||dims[3]<.2*(txt?$('objectText').value.split('\n').length:1));
  $(state.mode+'BoundsWarning').hidden=!invalid||!edit.changed&&edit.action!=='replace';
  if(!txt){
    $('imageBoxTitle').textContent=adjustable?'コピー・OCR の範囲':objectMode()?'位置とサイズ':locked?'画像の位置とサイズ':'配置する範囲';
    if(adjustable){
      off('copyObj',!box);off('ocrImageArea',!box);
    }
  }
  const clear=$(state.mode+'Form').querySelector('[data-act=clearBox]');
  clear.hidden=locked&&!adjustable;
  clear.textContent=figureMode()&&edit.item?'自動枠に戻す':'範囲をクリア';
  clear.disabled=adjustable&&(!box||sameObjectBox());
  $(state.mode+'Form').querySelector('[data-act=applyObj]').hidden=locked;
  off('applyObj',locked||!box||invalid||(!edit.item&&edit.action!=='add')||txt&&!edit.changed||
    (!txt&&edit.action==='move'&&!edit.changed)||(txt&&(edit.action==='add'||!state.doc.extract)&&!$('objectText').value.trim()));
  if(!locked)for(const b of all('[data-act=applyObj]'))b.textContent=txt?
    (edit.note?'印刷用の注釈を追加':printOnly()?'印刷用に反映':'変更を反映'):
    ({add:'画像を選択して追加…',move:'位置とサイズを反映',replace:'画像を選択して置換…',delete:'選択した画像を削除'})[edit.action];
}
async function selectObj(row){
  if(!row||edit.item===row||state.cmd)return;
  const items=edit.items;
  if(!await confirmEditLoss()||edit.items!==items||!items.includes(row))return;
  if(edit.action==='add'||edit.action==='delete'||row.locked)edit.action=state.mode==='text'?'change':'move';
  edit.item=row;edit.box=row.bbox.slice();edit.changed=false;edit.styleChanged=false;
  updateTabLabel(tab);
  if(state.mode==='text')$('objectText').value=row.text;
  editTools();refreshEditLayer();
}
async function objectAction(act,note=false){
  if(regionMode())return;
  if(state.mode==='text'&&printOnly()&&!(note?state.doc.rights.annotate:state.doc.rights.content))return;
  if(edit.item?.locked&&act!=='add')return;
  if(!await confirmEditLoss())return;
  edit.action=act;edit.changed=false;edit.styleChanged=false;edit.note=note;
  updateTabLabel(tab);
  if(act==='add'){
    edit.item=null;edit.box=null;
    $('objectText').value='';
  }else if(edit.item){edit.box=edit.item.bbox.slice();if(state.mode==='text')$('objectText').value=edit.item.text}
  editTools();drawLayers();
}
function updateBox(mode,i,value){
  const adjustable=adjustableRegion();
  if(mode!==state.mode||!adjustable&&(objectMode()||edit.item?.locked))return;
  if(!Number.isFinite(value)||!adjustable&&i>=2&&value<=0){
    const field=all('input',$(mode+'Geometry'))[i];
    field.blur();updateObjectApply();
    toast(i<2?'位置を数値で指定してください。':'幅と高さは 0 より大きい値を指定してください。');
    return;
  }
  const [w,h]=points(),[x,y,a,b]=edit.box||[20,20,w*.5,h*.2];
  const fields=[x,y,a-x,b-y];
  fields[i]=value;
  if(adjustable){
    const axis=i%2,limit=axis?h:w;
    fields[i]=i<2?clamp(value,0,limit-fields[i+2]):clamp(value,Math.min(1,limit-fields[axis]),limit-fields[axis]);
    all('input',$('imageGeometry'))[i].value=Number(fields[i].toFixed(1));
  }
  edit.box=[fields[0],fields[1],fields[0]+fields[2],fields[1]+fields[3]];
  updateEditChanged();refreshEditLayer();updateObjectApply();
}
function pictureAt(event,row){
  if(!event.detail||edit.changed||event.target.closest('.pictureNumber,.handle'))return row;
  const [x,y]=documentPoint(event);
  // A selected background must not make the smaller pictures unreachable.
  const contains=([l,t,r,b])=>x>=l&&x<=r&&y>=t&&y<=b;
  let hits=edit.items.filter(o=>o.visible&&contains(o.bbox));
  if(!hits.length&&objectMode()){
    const gap=2/(state.zoom*96/72);
    hits=edit.items.filter(o=>{
      const [l,t,r,b]=o.bbox;
      return o.visible&&contains([l-gap,t-gap,r+gap,b+gap]);
    });
  }
  if(hits.length<2)return hits[0]||row;
  const area=({visible:[l,t,r,b]})=>(r-l)*(b-t);
  // Hit the visible photograph first, even if another original image's
  // transparent or cropped margin covers it. Repeated clicks cycle.
  hits.sort((a,b)=>Number(contains(b.visible))-Number(contains(a.visible))||area(a)-area(b));
  return hits[(hits.indexOf(edit.item)+1)%hits.length];
}
function refreshEditLayer(){
  const view=edit.overlay;
  if(view&&view.area===layer()&&view.items===edit.items&&view.action===edit.action)view.update();
  else drawLayers();
}
function drawEdit(area){
  edit.overlay=null;
  const txt=state.mode==='text';
  if(txt ? !state.content : !edit.images)return;
  if(!txt&&state.drawer)edit.list?.resize();
  area.classList.add(txt?'textEditLayer':'pictureLayer');
  if(txt)$('textList').querySelector('.preview')?.classList.remove('preview');
  const scale=state.zoom*96/72,pageSize=points();
  if(txt&&!edit.items.length&&!edit.item)editTools();
  if(edit.action==='replaceAll')return;
  if(figureMode())area.classList.add('figureLayer');
  if(objectMode()){
    area.classList.add('objectLayer');
    // Keep dense object outlines and their click targets out of the way
    // while drawing. The cached canvas returns on leaving manual selection.
    if(!manualRegion())drawObjects(area);
  }
  function mark(row,rect,i,active,node){
    if(txt&&!textOnPage(rect,pageSize)){node?.remove();return}
    if(!node){node=el('div');area.append(node)}
    else node.replaceChildren();
    node.className='markBox '+(txt?'textMark':'picMark');
    if(!txt&&row&&!row.visible)node.classList.add('outsideClip');
    if(!txt&&!active&&edit.changed&&row===edit.item)node.classList.add('originalPosition');
    place(node,rect);node.dataset.number=i+1;
    if(txt&&(rect[2]-rect[0])*scale<18&&(rect[3]-rect[1])*scale<16)node.classList.add('compact');
    if(active){
      node.classList.add('selected');
      if(edit.action!=='delete'&&(!row?.locked||figureMode())){
        node.classList.add('move');
        for(let n=0;n<4;n++){
          const handle=el('span','handle');handle.dataset.corner=n;node.append(handle);
        }
      }
      if(txt)textNumber(node,rect,i+1,scale,pageSize);
    }
    if(row){
      if(!txt){
        const label=el('span','pictureNumber',String(i+1));
        const angle=visibleAngle(state.page);
        label.style.transform='rotate('+(-angle)+'deg)';
        const [w,h]=pageSize;
        const axis=(start,end,limit,reverse)=>reverse?
          'calc(100% - '+(4+Math.max(0,end-limit)*scale)+'px)':px(4+Math.max(0,-start)*scale);
        label.style.left=axis(rect[0],rect[2],w,angle===180||angle===270);
        label.style.top=axis(rect[1],rect[3],h,angle===90||angle===180);
        node.classList.toggle('tiny',(rect[2]-rect[0])*scale<(figureMode()?74:34)||(rect[3]-rect[1])*scale<(figureMode()?56:32));
        node.append(label);
      }
      node.title=txt?row.text:(i+1)+'　'+pictureTitle(row)+'　'+pictureTag(row);
      node.onclick=e=>{if(!ignoreClick)run(()=>selectObj(txt?row:pictureAt(e,row)))};
      if(txt){
        // The list may be rebuilt separately after a zoom or a page load.
        node.onpointerenter=()=>edit.list?.rows.get(i)?.classList.add('preview');
        node.onpointerleave=()=>edit.list?.rows.get(i)?.classList.remove('preview');
        node.ondblclick=()=>{if(edit.item===row){$('objectText').focus();$('objectText').select()}};
      }
    }
    return node;
  }
  // Keep page markers in place while typing, selecting or dragging. In
  // particular a click must not replace the target of a double-click.
  const marks=new Map();
  if(!objectMode())for(const [i,row] of edit.items.entries()){
    if(row===edit.item)continue;
    const node=mark(row,row.bbox,i,false);
    if(node)marks.set(row,node);
  }
  let current,index,selection,original,position,sample;
  function update(){
    area.classList.toggle('selectArea',edit.action==='add'||manualRegion()&&(!edit.box||objectMode()));
    if(current!==edit.item||position!==edit.box){
      original?.remove();original=null;
      if(current!==edit.item){
        if(current&&!objectMode()){
          const node=mark(current,current.bbox,index,false,selection);
          if(node)marks.set(current,node);else marks.delete(current);
        }else selection?.remove();
        current=edit.item;selection=marks.get(current);
        index=current?edit.items.indexOf(current):edit.items.length;
      }
      position=edit.box;
      if(position){
        if(current&&edit.changed&&position.some((v,i)=>Math.abs(v-current.bbox[i])>.1))
          original=mark(current,current.bbox,index,false);
        selection=mark(current,position,index,true,selection);
        if(current){
          if(selection)marks.set(current,selection);else marks.delete(current);
        }
      }else{selection?.remove();selection=null}
    }
    if(txt&&edit.box&&edit.changed&&!edit.item?.hidden){
      if(!sample){sample=el('div','proof');sample.append(el('span'));area.append(sample)}
      const span=sample.firstChild,text=$('objectText').value;
      span.textContent=text;
      sample.style.color=$('fontColor').value;
      sample.style.background=edit.item||!edit.note&&$('whiteBg').checked?'white':'transparent';
      place(sample,edit.box);
      const [l,t,r,b]=edit.box;
      span.style.fontSize=px(Math.max(1,(b-t)*scale/text.split('\n').length*.94));
      span.style.transform='scaleX('+(r-l)*scale/Math.max(span.offsetWidth,1)+')';
    }else{sample?.remove();sample=null}
  }
  edit.overlay={area,items:edit.items,action:edit.action,marks,update};
  update();
}
function editGesture(e){
  if(!['text','image'].includes(state.mode)||!layer()||!e.target.closest('.layers'))return null;
  if(e.target.closest('.markBox.selected.move')&&edit.box){
    const corner=e.target.dataset.corner;
    return {start:documentPoint(e),box:edit.box.slice(),mode:corner==null?'move':'resize',corner:Number(corner)};
  }
  if(edit.action==='add'||manualRegion())return {start:documentPoint(e),mode:'new'};
  return null;
}
function dragEdit(action,[u,v]){
  const [w,h]=points(),[x,y]=action.start;
  let rect;
  if(action.mode==='new')rect=[Math.min(x,u),Math.min(y,v),Math.max(x,u),Math.max(y,v)];
  else{
    const [l,t,r,b]=action.box;
    if(action.mode==='move'){
      const dx=clamp(u-x,-l,w-r),dy=clamp(v-y,-t,h-b);
      rect=[l+dx,t+dy,r+dx,b+dy];
    }else{
      const k=action.corner;
      // The text handles sit just outside the actual corners. Preserve
      // the grab offset so the PDF rectangle never jumps on first drag.
      if(state.mode==='text'){
        u=clamp(u+(k===0||k===3?l:r)-x,0,w);
        v=clamp(v+(k<2?t:b)-y,0,h);
      }
      rect=[k===0||k===3?u:l,k<2?v:t,k===1||k===2?u:r,k>=2?v:b];
    }
  }
  if(rect[2]-rect[0]<1||rect[3]-rect[1]<1)return;
  edit.box=rect;updateEditChanged();updateObjectApply();refreshEditLayer();
}

async function applyObj(){
  if(!edit.box||edit.item?.locked||regionMode())return;
  if(!['text','image'].includes(state.mode)||$(state.mode+'Form').querySelector('[data-act=applyObj]').disabled)return;
  if(state.mode==='image'&&edit.action==='move'&&!edit.changed)return;
  const row=edit.item,page=state.page;
  if(state.mode==='text'){
    if(!edit.changed||edit.action==='replaceAll')return;
    const text=$('objectText').value.replace(/\r/g,'');
    if(!text.trim()&&(!row||!state.doc.extract))return;
    if(!text.trim()&&row&&!await promptUser('文字を削除しますか？',row.text,['キャンセル','削除']))return;
    const cover=!row&&!edit.note&&!$('whiteBg').disabled&&$('whiteBg').checked;
    const textEdit={page,action:row?(text.trim()?'replace':'delete'):'add',object_id:row?.id};
    if(text.trim()){
      textEdit.text=text;
      if(!sameObjectBox())textEdit.bbox=edit.box;
      textEdit.color=$('fontColor').value.slice(1).match(/../g).map(c=>parseInt(c,16));
      if(cover)textEdit.white_background=true;
    }
    await mutate(edit.note?'printNote':'overlay',{textEdit});
  }else{
    if(edit.action==='delete'&&!await promptUser('選択した画像を削除しますか？','スキャン画像を削除すると本文も消える場合があります。',['キャンセル','削除']))return;
    await mutate('image',{page,objectId:row?.id,bbox:edit.box,action:edit.action,visibleOnly:edit.visibleOnly});
  }
}
async function replaceAll(){
  if(!allowMode('text')||!state.doc.extract||noteOnly())return;
  const from=$('replaceFrom').value,to=$('replaceTo').value;
  if(!from||from===to)throw new Error('異なる検索語と置換後の文字を指定してください。');
  const pages=parsePages($('replaceRange').value);
  const lines=[],encoder=new TextEncoder();let count=0,bytes=0;
  const ok=await busy('検索しています…',async task=>{
    for(const page of pages){
      if(task.cancel)return false;
      busyInfo('検索中　'+page+' / '+total()+' ページ');
      const data=await request('content',{page,replaceFrom:from,replaceTo:to});
      count+=data.count;
      // WebView requests are limited to 16 MiB, including the command.
      if(data.count)bytes+=encoder.encode(JSON.stringify(data.lines)).length;
      if(lines.length+data.lines.length>(printOnly()?10000:100000)||bytes>15*1024*1024)throw new Error('置換範囲を狭めてください。');
      for(const line of data.lines)lines.push(line);
    }
    return true;
  },true);
  if(!ok)return;
  if(!count)return toast('置換できる文字がありません。');
  if(await promptUser('置換を確認',count+' 箇所をまとめて変更します。\n「'+from+'」 → '+(to?'「'+to+'」':'削除')+'\n元のフォントと見た目が変わる場合があります。',['キャンセル','置換']))await mutate('overlay',{lines});
}
async function recognizeEditPage(region){
  const {epoch,page}=state;
  await changeMode('ocr');
  if(usable()&&!state.cmd&&state.mode==='ocr'&&state.epoch===epoch&&state.page===page)
    await recognize([page],region);
}
Object.assign(actions,{
  changeText:()=>objectAction('change'),addText:()=>objectAction('add'),addNote:()=>objectAction('add',true),
  originalBounds:()=>changeImageScope(false),visibleBounds:()=>changeImageScope(true),
  addImage:()=>objectAction('add'),moveImage:()=>objectAction('move'),replaceImage:()=>objectAction('replace'),deleteImage:()=>objectAction('delete'),
  replaceMode:async()=>{if(state.mode!=='text')await changeMode('text');if(state.mode==='text')await objectAction('replaceAll')},
  clearBox:()=>{edit.box=edit.item?.bbox.slice()||null;updateEditChanged();refreshEditLayer();updateObjectApply()},
  applyObj,replaceAll,
  ocrFromText:()=>recognizeEditPage(),
  ocrFromImage:()=>recognizeEditPage(),
  ocrImageArea:()=>{
    const region=pickedRegion();
    if(!region)return;
    const [w,h]=points();
    return recognizeEditPage(region.map((v,i)=>clamp(v,0,i%2?h:w)));
  },
  copyObj:async()=>{
    if(!state.doc?.extract||printOnly()&&state.mode!=='text')return;
    if(regionMode()){
      const bbox=pickedRegion();
      if(!bbox)return;
      await request('areaCopy',{page:state.page,bbox});
      return toast('選択範囲を画像としてコピーしました。');
    }
    if(!edit.item)return;
    if(state.mode==='text')return copy($('objectText').value);
    if(state.mode==='image'&&edit.item.visible){await request('imageCopy',{page:state.page,objectId:edit.item.id});toast('画像をコピーしました。')}
  }
});
