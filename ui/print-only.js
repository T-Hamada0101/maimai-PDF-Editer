// A protected document is never writable. Explicit permissions enable
// individual operations for the lifetime of a single, in-memory print draft.
function printOnly(){return !!(usable()&&state.doc.printOnly)}
function noteOnly(){return printOnly()&&state.doc.rights.annotate&&!state.doc.rights.content}
function allowMode(mode){
  if(!usable())return false;
  const d=state.doc;
  if(mode==='print')return !!d.printDpi;
  if(!d.protected||mode==='read'||mode==='ocr')return true;
  if(!d.printOnly)return false;
  if(mode==='text')return d.rights.content||d.rights.annotate;
  if(mode==='image')return d.rights.content;
  if(mode==='pages')return d.rights.assemble;
  return false;
}
function allowPrintChange(op,body){
  if(!printOnly()||state.mode==='print')return false;
  const d=state.doc;
  if(op==='undo'||op==='redo')return !!d[op];
  if(op==='printNote')return d.rights.annotate;
  if(op==='overlay'||op==='image')return d.rights.content;
  return op==='pages'&&d.rights.assemble&&['move','rotate','delete','blank','insert'].includes(body.action);
}
function printStatus(){
  if(!printOnly())return;
  const preview=state.mode==='print',pending=editModified();
  const changed=state.doc.temporary||state.doc.redo||pending;
  $('draftStatus').hidden=!changed;
  $('draftStatus').textContent=pending?'反映前の入力あり':state.doc.temporary?'一時変更あり':'取り消し済み';
  findButton('previewJob').hidden=preview;
  const cancel=findButton('discardJob');
  cancel.hidden=!preview&&!changed;
  cancel.textContent=preview?'キャンセル':'変更を破棄';
  cancel.title=preview?'印刷を中止して変更も破棄  Esc':'すべての一時変更を破棄して元の文書に戻る';
}
function showPrintAccess(){
  const d=state.doc,active=printOnly();
  $('printOnlyBar').hidden=!active;
  const text=findButton('text'),caption=noteOnly()?'注釈':labels.text;
  text.lastChild.textContent=caption;
  text.title=noteOnly()?'印刷用の注釈を追加':caption;
  $('text').querySelector('h2').textContent=noteOnly()?'印刷用の注釈':labels.text;
  findButton('print').title=d?.protected&&!d.printDpi?'この文書では印刷できません':'印刷プレビュー  Ctrl+P';
  findButton('save').title=d?.protected?'保護された文書は保存できません':'別名で保存  Ctrl+S';
  findButton('replaceMode').disabled=!!d?.protected&&(!d.extract||!d.rights.content);
  for(const b of all('#pages details,#pages hr:first-of-type,#pages hr:last-of-type,[data-act=extract]'))b.hidden=active;
  $('pictureModes').hidden=active;
  if(!active)return;
  const rights=d.rights,allowed=[];
  if(rights.content)allowed.push('文字','画像');
  if(rights.annotate)allowed.push('注釈');
  if(rights.assemble)allowed.push('ページ');
  $('printAccess').textContent=(allowed.length?allowed.join('・'):'印刷設定のみ')+'　'+d.printDpi+' dpi';
  $('printPolicy').textContent=allowed.length?'印刷後・キャンセル時・文書を閉じたときに変更を破棄します。':'ページの指定・印刷順・小冊子などを設定できます。';
  printStatus();
}

// Restore the user's ordinary controls when a temporary job ends. Never
// save the job settings, the edited pages or their thumbnails to storage.
let previousControls=null;
function rememberControls(){
  const orient=$('orientation');
  previousControls={...printSettings(),orientation:orient.disabled?orient.dataset.previous||'auto':orient.value,
    font:$('fontColor').value,background:$('whiteBg').checked,hidden:$('invisible').checked};
  $('invisible').checked=false;$('whiteBg').checked=false;
}
function clearJobUi(){
  printPlan=null;face=0;printTicket++;previewTicket++;
  $('paper').replaceChildren();$('printer').replaceChildren();off('printNow',true);
  for(const id of ['faceNo','printSummary','printerInfo','draftStatus','printAccess'])$(id).textContent='';
  for(const id of ['printRange','query','replaceRange','replaceFrom','replaceTo','objectText','pageRange','moveTo'])$(id).value='';
  $('dialog').querySelector('.description').textContent='';
  if(!previousControls)return;
  const p=previousControls;
  previousControls=null;
  color=p.color;rightBind=p.right;
  $('printMode').value=p.mode;$('margin').value=p.margin;$('copies').value=p.copies;
  $('paperScale').value=p.scale;$('orientation').value=p.orientation;
  $('orientation').disabled=false;delete $('orientation').dataset.previous;
  $('fontColor').value=p.font;$('whiteBg').checked=p.background;$('invisible').checked=p.hidden;
}
async function finishPrintJob(data){
  if(!printOnly()||state.cmd)return;
  const page=state.page,preview=state.mode==='print';
  let current;
  const result=await busy(data?'印刷を準備しています…':'一時変更を破棄しています…',async task=>{
    current=task;
    // Native session cleanup also covers driver errors and "No" in the
    // confirmation dialog. A failed IPC submit must not strand a draft.
    try{
      if(data)return await request('print',data);
      return await native('discardPrint');
    }catch(error){
      try{return {...await native('discardPrint'),error:error.message}}
      catch{return {closed:true,error:error.message}}
    }
  },data?'print':false);
  if(current.closeAfter){
    await closeDoc(current.closeAfter);
    return result;
  }
  if(!result?.meta){
    await closeDoc();
    throw new Error(result?.error||'印刷用の変更を破棄するため文書を閉じました。');
  }
  state.mode='read';state.last='print';state.drawer=false;state.hand=true;state.auto=false;
  clearJobUi();rememberControls();resetOCR();loadMeta(result.meta,page,true,true);
  focusZone('work');layout();await render();
  if(result.error)throw new Error(result.error+'\n印刷用の一時変更は破棄しました。');
  toast(result.printed?'プリンターに送信し、一時変更を破棄しました。':preview?
    '印刷をキャンセルし、元の文書に戻りました。':'一時変更を破棄し、元の文書に戻りました。');
  return result;
}
actions.previewJob=()=>changeMode('print');
actions.discardJob=()=>finishPrintJob();
