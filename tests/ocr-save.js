// The real worker, file writer and WebView2, with the picker redirected to
// fixed output names under a fresh test profile by the test-only host.
// Synchronous view for assertions only. Planning and saving both call Rust.
function layerDrafts(withAutomatic){
  const data=snapshotOCR({automatic:withAutomatic});
  if(!data)return [];
  const items=data.manual.map(item=>item.draft);
  for(const opts of data.automatic||[]){
    if(!background.saved.has(opts.page)&&!excludedAuto.has(opts.page))items.push(opts);
  }
  return items.sort((a,b)=>a.page-b.page);
}
async function chooseSave(label){
  const modal=document.getElementById('dialog');
  await waitForUI(()=>modal.open,'save confirmation: '+label,15000);
  const choice=all('.choices button',modal).find(b=>b.textContent===label);
  if(!choice)throw new Error('missing '+label+' in '+modal.innerText);
  choice.click();
}
async function discardOCRClose(){
  const close=closeDoc();
  await chooseSave('保存せず閉じる');
  await close;
}
async function checkOCRSave(assert,shot){
  assert(total()===8&&background&&$('includeOCR').checked&&state.settings.askAutoOCR,'OCR defaults');
  const send=native,starts=[];
  let mode='';
  native=(op,body={},files)=>{
    if(op==='ocrPrime'&&!body.poll)starts.push(body.page);
    if(op==='save'&&mode)body[mode]=true;
    return send(op,body,files);
  };
  const read=async page=>(await request('content',{page,detail:false})).text;
  const waitIndex=()=>waitForUI(()=>background&&!background.checking,'initial OCR status');
  await waitIndex();
  if(!background.paused)toggleIndex();
  await changeMode('ocr');
  const initial=state.doc.rev;
  const opts=recognitionOptions(1,model());
  const cached=await readOCR(opts);
  assert(!layerDrafts(true).length,'export-only OCR automatically embedded');
  const title=cached.lines.find(l=>l.text.includes('取扱説明書'));
  assert(title,'test title');
  await recognize([1],title.bbox);
  assert(hasPendingOCR()&&ocrRows().length===1&&layerDrafts(true).length===1,'region not isolated');
  const label='取扱説明書 テスト用';
  $('lineEdit').value=label;$('lineEdit').dispatchEvent(new Event('input'));
  const checkUnchanged=async()=>{
    assert(!state.doc.dirty&&state.doc.rev===initial&&!state.doc.undo&&ocr.line.text===label&&!(await read(1)).trim(),'cancel or failure mutated PDF');
  };
  const close=closeDoc();
  await chooseSave('キャンセル');await close;await checkUnchanged();
  mode='testPlain';
  const plain=saveAs();
  await chooseSave('追加せず保存');await plain;await checkUnchanged();
  assert(state.doc.file==='plain.pdf'&&unsaved(),'save without OCR dropped the pending correction');
  for(mode of ['testCancel','testFail','']){
    if(!mode){
      for(const [from,at] of [[1,2],[2,1]]){
        await mutate('pages',{action:'move',pages:[from],at},at);
        assert(ocrModified()&&ocr.line?.text===label&&ocr.line.page===at&&ocr.pages.get(at)?.region&&
          excludedAuto.has(at)&&!excludedAuto.has(from),'lost correction or scope after move');
      }
    }
    const save=saveAs();
    await chooseSave('追加して保存');
    let failed=false;
    try{await save}catch(e){failed=e.message.includes('作成できません')}
    assert(failed===(mode==='testFail'),'wrong save result '+mode);
    if(mode)await checkUnchanged();
  }
  assert(state.doc.file==='partial.pdf'&&!state.doc.dirty&&state.doc.undo&&!state.doc.ocrSaved.length,'region marked full');
  assert(foldSearch(await read(1))===foldSearch(label),'partial included unselected text');
  await actions.undo();assert(!(await read(1)).trim()&&state.doc.dirty,'undo partial save');
  assert(ocr.pages.get(1)?.region&&ocr.pages.get(1)?.lines[0].text===label&&ocrModified(),'undo lost the saved correction');
  await actions.redo();assert(!state.doc.dirty&&foldSearch(await read(1))===foldSearch(label),'redo partial save');
  assert(!unsaved()&&!ocr.pages.size&&excludedAuto.has(1),'redo restored stale draft or lost exclusion');
  await closeDoc();await openDoc();await waitIndex();
  assert(!background.done.size&&!background.bytes,'partial reopened as complete');
  await waitForUI(()=>background.done.size===8&&!background.current,'automatic OCR of partial document',110000);
  assert(background.automatic.size===8&&!state.doc.dirty&&starts.includes(1),'missing background candidates');
  assert(layerDrafts(true).length===8,'auto pages missing');
  await setAskAutoOCR(false);
  assert(await saveDocument(true,tab),'opt-out for auto-only confirmation');
  await setAskAutoOCR(true);
  const quit=closeDoc('quit');
  await waitForUI(()=>$('dialog').open,'quit OCR confirmation',15000);
  assert($('dialogMessage').innerText.includes('8 ページ')&&$('dialogMessage').querySelector('input'),'auto confirmation');
  await shot('save-confirmation');
  await chooseSave('キャンセル');await quit;
  assert(!state.doc.dirty&&state.doc.file==='partial.pdf','cancel quit');
  const finish=closeDoc();
  await chooseSave('別名で保存');await finish;
  assert(!state.doc,'save on close failed');
  starts.length=0;
  await openDoc();await waitIndex();
  assert(state.doc.file==='full.pdf'&&background.saved.size===8&&background.done.size===8&&!background.bytes,'missing saved pages');
  $('query').value='車いす';await search();
  assert(state.hits.length&&state.hits.every(h=>!h.ocr),'search not using PDF text');
  actions.closeSearch();
  const content=foldSearch(await read(1));
  assert(content.split(foldSearch('取扱説明書')).length===2&&content.includes(foldSearch(label))&&content.length>100,'duplicated or lost correction');
  await go(1);await changeMode('ocr');
  await sleep(2200);
  assert(!starts.length&&!background.bytes&&!background.current,'automatic inference on reopen');
  assert((await request('ocrPrime',opts)).status==='saved','worker ignored saved marker');
  await shot('saved-pages');
  await actions.ocrHere();
  assert(!ocr.pages.get(1).cached&&ocr.flat.length>1&&ocr.flat.every(l=>l.existing),'manual OCR or duplicate suppression');
  assert(ocr.flat.every(l=>l.pdfPaint==='invisible')&&!layer().querySelector('.pdfText')&&!$('ocrInfo').querySelector('.pdfTextKey'),'saved OCR marked as visible');
  assert(ocr.rows.get(ocr.line)?.children[1].dataset.kind==='透明'&&$('lineHint').textContent.includes('透明文字'),'missing invisible label');
  const green=layer().querySelector('.ocrMark.ok:not(.selected)');
  const stroke=green&&getComputedStyle(green);
  assert(stroke?.outlineStyle==='dashed'&&stroke.outlineColor.includes('0.82')&&stroke.borderTopWidth==='0px','high-confidence OCR frame not emphasized');
  await shot('invisible-text');
  starts.length=0;
  await clearOCR();await changeMode('pages');await actions.rotateRight();
  assert(state.doc.ocrSaved.length===7&&!state.doc.ocrSaved.includes(1),'changed page still complete');
  await background.initial;
  assert(background.skipped.has(1)&&!nextIndexPage(background)&&!starts.length,'cleared page re-indexed before re-enable');
  await handleBridgeOCR('ocrExclude',{page:1,excluded:false});
  await waitForUI(()=>background.done.size===8&&!background.current,'automatic OCR of modified page',30000);
  assert(starts.length===1&&starts[0]===1,'wrong pages automatically recognized after edit');
  await openDoc();
  const other=activeTab;
  assert(other!==tab&&other.state.doc.ocrSaved.length===8,'second tab not independent');
  const inactiveClose=other.dispatch('closeFile',{tab});
  await chooseSave('キャンセル');await inactiveClose;
  assert(activeTab===other&&openTabs.length===2&&state.doc.dirty,'inactive close lost changes');
  await other.dispatch('closeFile');
  assert(activeTab===tab&&openTabs.length===1,'original tab not restored');
  await actions.undo();assert(state.doc.ocrSaved.length===8&&!state.doc.dirty,'lost saved state on undo');
  await actions.askAutoOCR();assert(!state.settings.askAutoOCR,'prompt opt-out');
  await actions.askAutoOCR();assert(state.settings.askAutoOCR,'prompt re-enable');
  await closeDoc();
  assert(!state.doc,'unexpected duplicate save');
  await testStage('PASS partial and complete save, cancelled and failed save, move, passive reopen, manual retry, existing text, single changed page, tabs and undo');
}
