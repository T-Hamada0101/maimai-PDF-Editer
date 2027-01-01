// Run one reproduction per fresh WebView2 profile. Only the native file
// picker is redirected. Recognition, PDF writing and history use real workers.
async function checkOCRRegression(assert,scenario){
  const read=async page=>(await request('content',{page,detail:false})).text.trim();
  const waitReady=()=>waitForUI(()=>background&&!background.checking&&!background.current&&
    background.done.size===total(),'OCR completed for '+model(),95000);
  const status=async()=>{
    const info=await request('ocrPlan',{ocrState:snapshotOCR({automatic:true}),withAutomatic:true});
    await native('cancelOcrSave',{ticket:info.ticket});
    return info;
  };
  const save=async(label='追加して保存')=>{
    const pending=saveAs();
    if(label)await chooseSave(label);
    assert(await pending,'save failed');
    await background.initial;
  };
  const change=async(id,value)=>{
    if(id==='model')$(id).value=value;else $(id).checked=value;
    $(id).dispatchEvent(new Event('change'));await waitReady();
  };
  const reopen=async()=>{
    await closeDoc();await openDoc();await background.initial;
    assert(background.saved.size===total()&&!background.bytes&&!background.current,'automatic inference on saved PDF');
  };
  const pass=message=>testStage('PASS '+scenario+' '+message);
  await background.initial;
  assert(!state.doc.protected&&$('includeOCR').checked&&state.settings.askAutoOCR,'missing save defaults');
  if(scenario==='cache'){
    // Export before the first idle tick. The raw result can be reused by
    // automatic OCR but cannot publish a search index by itself.
    await changeMode('convert');
    await chooseFormat('txt',false);
    assert(!background.paused&&!background.current&&!background.done.size,'expected a fresh queue');
    const output=await writeExport();
    assert(output?.output.bytes>100,'no TXT output');
    const info=await request('ocrStatus',indexOptions());
    assert(info.pages.join()==='1'&&!info.automatic.length,'wrong export model or automatic promotion');
    assert(!background.done.size&&nextIndexPage(background)===1&&!layerDrafts(true).length,'export consumed automatic OCR');
    await scanSearch('果樹園');
    assert(!state.hits.length,'export-only cache became searchable');
    const send=native,primes=[];
    native=async(op,body,files)=>{
      const reply=await send(op,body,files);
      if(op==='ocrPrime')primes.push(reply.status);
      return reply;
    };
    try{
      await changeMode('read');await waitReady();
      await waitForUI(()=>state.hits.length===1,'automatic result missing from active search');
    }finally{native=send}
    assert(background.automatic.has(1)&&layerDrafts(true).length===1,'automatic candidate missing');
    // A fresh inference always starts with "pending". Reuse is ready
    // immediately, even though the automatic index itself consumes memory.
    assert(primes.join()==='ready'&&(await request('ocrStatus',indexOptions())).automatic.join()==='1',
      'export cache was not reused '+primes);
    actions.closeSearch();
    await save();await reopen();
    const text=await read(1);
    assert(text.includes('果樹園')&&text.length>100,'missing OCR text after TXT export');
    return pass('TXT before automatic OCR, one indexed page, saved and reopened '+text.length+' characters');
  }
  if(scenario==='omission'){
    await changeMode('ocr');await waitReady();
    const before=await status();
    await recognize([1]);
    const term='果樹園',row=ocr.flat.find(l=>canAddOCR(l)&&l.text.includes(term));
    assert(row,'missing demo row');
    await chooseLine(row);
    $('lineEdit').value='';$('lineEdit').dispatchEvent(new Event('input'));
    const after=await status();
    assert(after.complete===1&&after.lines===before.lines-1&&after.lines>0,'omission lost the completion marker');
    await save();await reopen();
    await scanSearch(term);
    assert(!state.hits.length&&!(await read(1)).includes(term),'omitted text returned on reopen');
    return pass('omitted one row, saved '+after.lines+' rows, skipped automatic recognition');
  }
  if(scenario==='inactive'){
    await waitForUI(()=>background.current===1&&!background.running,'first pending request');
    await openDoc();
    const other=activeTab;
    assert(other!==tab&&openTabs.length===2,'second tab');
    // Observe worker completion without updating the inactive tab's queue.
    const deadline=performance.now()+30000;
    while(!(await request('ocrStatus',indexOptions())).automatic.includes(1)){
      assert(performance.now()<deadline,'inactive inference timeout');
      await sleep(100);
    }
    assert(background.current===1&&!background.automatic.size,'inactive tab already polled');
    const close=other.dispatch('closeFile',{tab});
    await chooseSave('キャンセル');await close;
    assert(activeTab===other&&openTabs.length===2&&background.automatic.has(1)&&
      background.done.has(1)&&!background.current,'completed result missed by close');
    const finish=saveDocument(true,other);
    await chooseSave('別名で保存');
    assert(await finish&&activeTab===other&&state.doc.ocrSaved.join(',')==='1','wrong inactive save');
    await other.dispatch('closeFile');
    assert(activeTab===tab&&openTabs.length===1,'original tab did not resume');
    return pass('cancel and save only the finished page in an inactive tab');
  }
  await changeMode('ocr');await waitReady();
  if(scenario==='manual'){
    assert(background.saved.size===total()&&!background.bytes,'expected fully saved document');
    await change('model','mixed-v1');
    const opts=recognitionOptions(1,model());
    const baseline=foldSearch(await read(1));
    // Inspect the cached recognition directly, without publishing a review.
    const rows=(await request('ocr',opts)).lines;
    const extra=rows.find(l=>canAddOCR(l)&&l.text.trim()&&!baseline.includes(foldSearch(l.text)));
    assert(extra,'fixture needs a new location in mixed-v1');
    const term=extra.text.trim(),hits=await request('ocrFind',{...opts,term});
    assert(hits.length,'worker did not find extra text');
    const count=()=>state.hits.filter(h=>h.page===1&&h.ocr).length;
    $('query').value=term;await search();
    assert(!count(),'worker-only cache leaked into a saved page search');
    // A native hit on a different page can switch the UI to read mode.
    await changeMode('ocr');await go(1);
    assert(await actions.ocrHere(),'manual recognition was not started');
    await waitForUI(()=>count()===hits.length,'active search missed new OCR text');
    actions.closeSearch();$('query').value=term;await search();
    assert(count()===hits.length&&!background.automatic.size,'new search missed or duplicated manual text');
    await showHit(state.hits.findIndex(h=>h.ocr&&h.page===1));
    assert(state.hit?.ocr&&searchJob.selected===state.hit,'manual hit not selected');
    await changeMode('ocr');
    const pdfHits=state.hits.filter(h=>!h.ocr);
    await clearOCR();
    assert(!count()&&!searchJob.checked.has(1),'cleared manual matches still searchable');
    assert(!state.hit?.ocr&&!searchJob.selected?.ocr&&searchJob.scroll.children.length===state.hits.length,'stale selection or search rows');
    assert(pdfHits.every(h=>state.hits.includes(h))&&state.term===term,'clearing removed PDF matches or query');
    await actions.ocrHere();
    await waitForUI(()=>count()===hits.length,'second manual OCR missing after clear');
    await recognize([2]);
    await waitForUI(()=>searchJob.checked.has(2),'second saved page not searched');
    await go(1);
    const cancel=clearOCR();await chooseSave('キャンセル');await cancel;
    assert(count()===hits.length&&searchJob.checked.has(1),'cancel changed search results');
    const clear=clearOCR();await chooseSave('このページ');await clear;
    assert(!count()&&!searchJob.checked.has(1)&&searchJob.checked.has(2)&&ocr.pages.has(2),'page-only clear affected wrong results');
    await clearOCR();await go(1);
    // Delay the first real worker reply until the page is cleared and
    // recognized again. A late reply must not duplicate the new results.
    const send=native;
    let release;
    native=async(op,body={},files)=>{
      const response=await send(op,body,files);
      if(op==='ocrFind'&&body.page===1&&!release)return new Promise(resolve=>{release=()=>resolve(response)});
      return response;
    };
    try{
      await actions.ocrHere();await waitForUI(()=>!!release,'first worker reply');
      await clearOCR();
      await actions.ocrHere();await waitForUI(()=>count()===hits.length,'replacement search');
      release();await sleep(0);
      assert(count()===hits.length&&searchJob.scroll.children.length===state.hits.length,'stale worker reply restored');
    }finally{native=send;release?.()}
    // Fill the second page's cached text with more matches than the result
    // cap. Once the first-page manual hits disappear the list should refill.
    const cached=nativeText.get(2),many=(term+' ').repeat(maxSearchHits+1);
    nativeText.set(2,{text:many,folded:foldSearch(many)});
    try{
      actions.closeSearch();$('query').value=term;await search();
      assert(count()&&state.hits.length===maxSearchHits,'search did not reach its cap');
      await changeMode('ocr');await go(1);showResults(false);
      await clearOCR();await waitForUI(()=>!searchJob.reading,'refill search after clear');
      assert(state.hits.length===maxSearchHits&&state.hits.every(h=>!h.ocr)&&!searchJob.checked.has(1),'truncated search not refilled');
      assert(state.mode==='ocr'&&state.page===1&&$('results').hidden,'refresh moved the view');
    }finally{if(cached)nativeText.set(2,cached);else nativeText.delete(2)}
    return pass('manual search, clear, cancellation, one-page clear, delayed reply and hit limit');
  }
  assert(background.automatic.size===total(),'expected automatic candidates');
  const initial=await status();
  if(scenario==='narrow'){
    const rows=(await request('ocr',recognitionOptions(1,model()))).lines;
    const first=rows.find(l=>l.text.trim()==='1234567890');
    assert(first?.unchecked&&!first.existing,'narrow gap counted as complete '+JSON.stringify(initial));
    assert(initial.uncertain.join()==='1'&&!initial.complete&&initial.lines===5,'wrong narrow gap plan');
    await save();
    const text=foldSearch(await read(1));
    assert(!state.doc.ocrSaved.length&&text.includes('123467890')&&text.includes('5026680713'),'wrong narrow gap save');
    await closeDoc();await openDoc();await waitReady();
    assert(background.automatic.has(1)&&!background.saved.has(1),'incomplete page skipped on reopen');
    const retry=await status();
    assert(!retry.lines&&!retry.complete&&retry.uncertain.join()==='1','narrow gap incorrectly resolved on retry');
    return pass('narrow gap held, unrelated rows saved, no completion marker');
  }
  if(scenario==='ambiguous'){
    assert(initial.uncertain.join(',')==='1'&&initial.lines===4&&!initial.complete,'ambiguous number accepted');
    await save();
    const text=await read(1);
    assert(!state.doc.ocrSaved.length&&text.includes('XYZ')&&!text.includes('4567890')&&
      foldSearch(text).includes('5026680713'),'ambiguous token or unrelated numbers changed');
    return pass('only the ambiguous word held back, no completion marker');
  }
  if(scenario==='tokens'){
    const prefix=['4567890','0713','DEFGHIJ','6918','23456781'];
    const expected=[prefix,prefix,
      ['123','7890','50','13','ABC','GHIJ','RS','18','23456781'],
      ['1234567','5026','ABCDEFG','RS24','23456781']];
    for(const page of allPages()){
      const rows=(await request('ocr',recognitionOptions(page,model()))).lines;
      const missing=rows.filter(canAddOCR).map(l=>l.text.trim());
      const existing=rows.filter(l=>l.existing);
      assert(existing.length>0&&existing.every(l=>l.pdfPaint===(page===2?'visible':'invisible')),'wrong PDF text paint on page '+page);
      assert(rows.filter(canAddOCR).every(l=>!l.pdfPaint),'new OCR marked as PDF text');
      assert(JSON.stringify(missing)===JSON.stringify(expected[page-1]),'wrong additions '+page+' '+JSON.stringify(missing));
      assert(!rows.some(l=>l.unchecked),'unresolved test digits');
    }
    assert(initial.lines===24&&initial.complete===4,'incomplete mixed-word plan');
    await save();await reopen();
    for(const term of ['1234567890','5026680713','ABCDEFGHIJ','RS24356918']){
      $('query').value=term;await search();
      assert(state.hits.length===4&&state.hits.every(h=>!h.ocr),'full token not searchable '+term);
      actions.closeSearch();
    }
    for(const page of allPages()){
      const text=foldSearch(await read(page));
      for(const term of expected[page-1])assert(text.includes(foldSearch(term)),'missing '+term);
      const rows=(await request('ocr',recognitionOptions(page,model()))).lines;
      assert(rows.every(l=>l.existing),'second pass would duplicate digits on page '+page);
      if(page===2){
        assert(rows.some(l=>l.pdfPaint==='visible'&&l.text.trim()==='ABCDEFG'),'native word lost after save');
        assert(rows.filter(l=>l.text.trim()!=='ABCDEFG').every(l=>l.pdfPaint!=='visible'),'mixed words shown as visible text');
      }else assert(rows.every(l=>l.pdfPaint==='invisible'),'saved transparent text misclassified');
    }
    return pass('visible and hidden prefixes, middle and suffix, whole token search on reopen');
  }
  assert(total()===2,'expected two pages');
  if(scenario==='tail'||scenario==='nohint'){
    const tail=scenario==='tail';
    assert(!initial.lines&&!background.saved.size,'expected metadata only');
    assert(initial.complete===(tail?2:0)&&initial.noHint===!tail,'wrong metadata plan');
    await save(tail?null:'保存に進む');
    assert(state.doc.ocrSaved.length===(tail?2:0)&&!unsaved(),'wrong completion after saving');
    if(tail)await reopen();
    return pass(tail?'192 trailing spaces, reopened without OCR':'repaired PDF saved without completion');
  }
  assert(initial.lines>10&&initial.complete===2,'empty scan');
  if(scenario==='model'){
    await change('model','mixed-v1');
    assert(background.automatic.size===2&&(await status()).lines>0,'lost second model');
    await change('model','standard');
    assert((await status()).lines===initial.lines,'lost first model');
    await change('orient',false);
    assert(background.automatic.size===2&&(await status()).lines>0,'lost fixed orientation');
    await change('orient',true);
    assert((await status()).lines===initial.lines,'lost auto orientation');
    await save();await reopen();
    assert((await read(1)).length>100&&(await read(2)).length>100,'missing text after settings restored');
    return pass('standard to mixed-v1 and back, automatic to fixed and back, saved '+initial.lines+' lines');
  }
  const selectOne=async page=>{
    const data=await request('ocr',recognitionOptions(page,model()));
    await recognize([page],data.lines[0].bbox);
    assert(ocr.flat.length===1&&hasPendingOCR(),'expected one row');
  };
  if(scenario==='split'){
    await selectOne(1);await clearOCR();
    await changeMode('pages');
    const split=pages=>mutate('pages',{action:'split',pages,vertical:true,reverse:false,fraction:.5},1);
    const excluded=(...pages)=>assert(excludedAuto.size===pages.length&&pages.every(n=>excludedAuto.has(n)),
      'wrong split exclusions '+[...excludedAuto]+' expected '+pages);
    await split([1]);
    assert(total()===3,'split did not produce three pages');
    excluded(1,2);
    await actions.undo();excluded(1);
    await actions.redo();excluded(1,2);
    await actions.undo();
    await mutate('pages',{action:'move',pages:[1],at:2},2);excluded(2);
    await split([1,2]);excluded(3,4);
    await actions.undo();excluded(2);
    await actions.undo();excluded(1);
    await split([1,2]);excluded(1,2);
    await actions.undo();excluded(1);
    await actions.redo();excluded(1,2);
    await actions.undo();
    await split([1]);await background.initial;
    assert(background.skipped.size===2&&!nextIndexPage(background)&&background.automatic.has(3),
      'split halves returned to the automatic queue');
    // Re-enable both, then exclude again after publishing genuine indices.
    for(const page of [1,2])await handleBridgeOCR('ocrExclude',{page,excluded:false});
    await waitReady();
    for(const page of [1,2])await handleBridgeOCR('ocrExclude',{page,excluded:true});
    assert(background.automatic.size===3&&layerDrafts(true).map(d=>d.page).join()==='3','split halves returned to automatic save');
    await save();
    assert(state.doc.ocrSaved.join()==='3'&&!(await read(1))&&!(await read(2))&&(await read(3)).length>100,'wrong split text saved');
    return pass('cleared split page, undo/redo, multiple splits and saved page 3 only');
  }
  if(scenario==='empty'){
    await recognize([1]);await clearOCR();
    await selectOne(2);
    $('lineEdit').value='';$('lineEdit').dispatchEvent(new Event('input'));
    const empty=await status();
    assert(!empty.lines&&!empty.complete,'empty row should not be saved');
    await save(null);
    assert(!unsaved()&&!tab.dirty&&!hasPendingOCR()&&!state.doc.ocrSaved.length,'dirty after empty save');
    assert(!(await read(1))&&!(await read(2)),'automatic OCR reintroduced exclusions');
    assert(await saveDocument(true,tab),'empty row blocked closing');
    return pass('only row blank, no text, no second prompt');
  }
  assert(scenario==='scope'||scenario==='clear','unknown regression '+scenario);
  const clear=scenario==='clear';
  if(!clear){
    // Exercise the authorized-tab adapter against a real worker. The
    // named-pipe grant and handshake are tested separately by the host.
    const opts=recognitionOptions(1,model());
    const page=await request('ocr',opts);
    const region=page.lines[0].bbox;
    const denied=async fn=>{try{await fn();return false}catch{return true}};
    assert(recognitionKey({...opts,manual:90,orient:true})!==recognitionKey({...opts,manual:undefined,orient:true}),
      'fixed angle was treated as automatic');
    const result=await handleBridgeOCR('ocrRecognize',{...opts,region});
    assert(result.lines.length===1&&ocr.flat.length===1&&ocr.pages.get(1).region,'bridge region not isolated');
    assert(await denied(()=>handleBridgeOCR('ocrRecognize',opts)),'full-page request replaced the region');
    const index=ocr.flat[0].index,original=ocr.flat[0].text,term='OCRTESTDRAFT6642';
    await handleBridgeOCR('ocrCorrect',{page:1,index,text:term});
    const listed=await handleBridgeOCR('ocrList',{page:1});
    assert(listed.modified&&listed.pages[0].lines[0].text===term,'bridge correction missing from list');
    const exported=await exportOCRRows(1,model()==='standard'?'mixed-v1':'standard');
    assert(exported.reused&&exported.rows.length===1&&linesText(exported.rows)===term,
      'export model widened scope or discarded correction');
    await scanSearch(term);
    const matches=()=>state.hits.filter(h=>h.page===1&&h.ocr).length;
    assert(matches()===1,'corrected draft not searchable');
    const edit=value=>{$('lineEdit').value=value;$('lineEdit').dispatchEvent(new Event('input'))};
    edit('画面で訂正');
    await waitForUI(()=>!matches(),'previous correction remained searchable');
    assert(await denied(()=>handleBridgeOCR('ocrCorrect',{page:1,index,text:'AI'})),
      'live human correction was overwritten');
    assert(await denied(()=>handleBridgeOCR('ocrClear',{page:1})),'live human correction was cleared');
    actions.closeSearch();edit(original);
    await handleBridgeOCR('ocrClear',{page:1});
    assert(!ocr.pages.has(1)&&excludedAuto.has(1),'bridge clear widened automatic saving');
  }
  await selectOne(1);
  if(clear){
    // An unsaved scan still has an automatic full-page search index.
    $('query').value=ocr.flat[0].text.trim();await search();
    const automatic=state.hits.filter(h=>h.ocr&&h.page===1);
    assert(automatic.length,'missing automatic matches before clear');
    await changeMode('ocr');await go(1);await clearOCR();
    assert(automatic.every(h=>state.hits.includes(h))&&searchJob.checked.has(1),'clear removed automatic matches');
    actions.closeSearch();
  }
  const selected=await status();
  assert(selected.lines>0&&selected.lines<initial.lines&&selected.complete===1,'failed to limit first page');
  const checked=async page=>{
    await background.initial;
    assert(excludedAuto.has(page)&&!excludedAuto.has(3-page)&&
      (clear?!ocr.pages.size:ocr.pages.get(page)?.region&&ocr.flat.length===1),'lost draft or clear');
    assert(!layerDrafts(true).some(d=>d.page===page&&!d.region),'automatic page escaped scope');
  };
  await changeMode('pages');await go(2);await actions.rotateRight();await checked(1);
  await actions.undo();await checked(1);
  await actions.redo();await checked(1);
  await actions.undo();await checked(1);
  // Changed geometry cannot reuse the selected boxes. Keep the exclusion
  // until Undo restores the original page and its exact scope.
  await go(1);await actions.rotateRight();await background.initial;
  assert(excludedAuto.has(1)&&!ocr.pages.has(1)&&!layerDrafts(true).some(d=>d.page===1),'changed page widened scope');
  await actions.undo();await checked(1);
  await mutate('pages',{action:'move',pages:[1],at:2},2);await checked(2);
  await actions.undo();await checked(1);
  await actions.redo();await checked(2);
  await actions.undo();await checked(1);
  // Deletion detaches the draft. Undo must recover even a cleared page.
  await mutate('pages',{action:'delete',pages:[1]},1);
  assert(!excludedAuto.size&&!ocr.pages.size,'wrong page inherited removed scope');
  await actions.undo();await checked(1);
  await mutate('pages',{action:'split',pages:[1],vertical:true,reverse:true,fraction:.5},1);
  assert(!ocr.pages.size&&excludedAuto.has(1)&&excludedAuto.has(2)&&!excludedAuto.has(3),'split widened the selected scope');
  await actions.undo();await checked(1);
  const after=await status();
  assert(after.lines===selected.lines&&after.complete===1,'plan changed across history');
  await save();
  assert(state.doc.ocrSaved.join(',')==='2'&&!!(await read(1))===!clear,'whole page was saved');
  assert((await read(1)).length<100&&(await read(2)).length>100,'wrong saved range');
  return pass('rotation, move, deletion, undo and redo, '+after.lines+' of '+initial.lines+' rows');
}
