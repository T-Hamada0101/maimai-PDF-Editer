// ui-test only. Grant through the actual modal and verify the complete
// WebView -> host -> --mcp stdio -> named pipe -> WebView round trip.
async function checkGUIBridge(assert,shot){
  assert(usable()&&!guiShare&&$('stopAI').hidden,'unexpected initial grant');
  const menu=()=>{
    actions.menu();
    const item=findButton('shareAI');
    assert(item,'missing AI command');
    return item;
  };
  if(state.doc.protected){
    assert(menu().disabled,'protected tab offers sharing');
    closeMenu();
    let denied=false;
    try{await native('bridgeStart',{permissions:{text:true,images:true,edit:true}})}
    catch{denied=true}
    assert(denied&&!guiShare,'protected native share');
    return testStage('bridge protected document denied');
  }
  // Keep the first recognition inspect-only, even while driving the dialogs.
  if(!background.paused)toggleIndex();
  await background.initial;
  let target={};
  const rpc=async(name,extra={},ok=true)=>{
    const args=name==='pdf_attach_gui'?extra:name==='pdf_info'?{document_id:target.document_id}:{...target,...extra};
    const result=await native('test',{stage:'bridge-tool',name,arguments:args});
    assert(result.ok===ok,'unexpected '+name+' status '+(result.error||'success'));
    if(ok&&result.document_id)target.document_id=result.document_id;
    if(ok&&result.revision)target.revision=result.revision;
    if(ok&&name==='pdf_attach_gui')assert(target.document_id&&target.revision===1,'missing session revision');
    return result;
  };
  const grant=async(full)=>{
    const d=$('dialog');
    menu().click();
    await waitForUI(()=>d.open&&!!d.querySelector('.shareOptions input[type=checkbox]'),'permissions');
    const checks=all('.shareOptions input[type=checkbox]',d);
    assert(checks.length===3&&checks.every(c=>!c.checked),'permissions were not opt-in');
    if(full){
      checks.forEach(c=>c.click());
      await shot('gui-bridge-permissions');
    }
    d.querySelector('.choices .primary').click();
    await waitForUI(()=>d.open&&!!d.querySelector('.shareOptions input[readonly]'),'connection code');
    const field=d.querySelector('.shareOptions input[readonly]'),code=field.value;
    assert(code.startsWith('M1-')&&!$('stopAI').hidden,'grant not visible');
    d.querySelector('.choices button').click(); // leave the user's clipboard untouched
    await waitForUI(()=>!d.open&&!field.value,'close connection code');
    await rpc('pdf_attach_gui',{code});
    return code;
  };

  menu().click();
  await waitForUI(()=>$('dialog').open,'permission cancel');
  $('dialog').querySelector('.choices button').click();
  await sleep(40);
  assert(!guiShare&&$('stopAI').hidden,'cancel created a grant');
  const old=await grant(false);
  const rotate=(ok=true)=>rpc('pdf_page_edit',{action:'rotate',pages:[1],angle:90},ok);
  const rev=state.doc.rev;
  await rpc('pdf_text',{page:1},false);
  await rpc('pdf_render',{page:1,edge:500},false);
  await rotate(false);
  assert(state.doc.rev===rev&&!state.doc.dirty,'restricted grant mutated document');
  await rpc('pdf_close');
  await actions.stopAI();
  assert(!guiShare&&$('stopAI').hidden,'grant remained active');
  await rpc('pdf_attach_gui',{code:old},false);
  await testStage('bridge gated content, edits and revoked code');

  const code=await grant(true);
  await rpc('pdf_text',{page:1});
  assert((await rpc('pdf_render',{page:1,edge:500})).hasImage,'missing PNG');
  await rpc('pdf_ocr',{pages:[1],mode:'inspect'});
  const inspected=await request('ocr',recognitionOptions(1,model()));
  assert(inspected.cached&&!ocr.pages.size,'inspect published a draft or missed the cache');
  for(const name of ['mixed-v1','standard']){
    $('model').value=name;$('model').dispatchEvent(new Event('change'));await background.initial;
  }
  assert(background.paused&&!background.done.has(1)&&!background.automatic.has(1)&&
    !$('indexToggle').disabled&&nextIndexPage(background)===1,'inspect consumed an automatic page');
  const word=inspected.lines.find(l=>canAddOCR(l)&&l.text.trim().length>=3)?.text.trim();
  if(word){
    const term=word.slice(0,30);
    const matches=async(expected,label)=>{
      const count=()=>state.hits.filter(h=>h.page===1).length;
      if(searchJob?.term===term){
        $('query').value=term;await search();
        assert(count()===expected,label+' stale search');
      }
      await scanSearch(term);
      const remote=await rpc('pdf_search',{term,pages:[1]});
      assert(!searchJob.error&&count()===expected&&remote.count===expected,label+' GUI/MCP mismatch');
    };
    const base=(await rpc('pdf_search',{term,pages:[1],include_ocr:false})).count;
    await matches(base,'inspect');
    await rpc('pdf_ocr',{pages:[1],mode:'manual'});
    await waitForUI(()=>state.hits.some(h=>h.ocr&&h.page===1),'manual result');
    const active=state.hits.filter(h=>h.page===1).length;
    await matches(active,'manual');
    await rpc('pdf_ocr_clear',{page:1});
    assert(!background.done.has(1)&&background.skipped.has(1)&&nextIndexPage(background)!==1,
      'cleared manual cache counted as automatic');
    if(total()===1)assert($('indexCount').textContent.includes('対象なし')&&$('indexFoot').dataset.state!=='done',
      'excluded page displayed as complete');
    await matches(base,'clear');
    for(const excluded of [false,true,false]){
      await rpc('pdf_ocr_exclude',{page:1,excluded});
      assert(background.skipped.has(1)===excluded&&(nextIndexPage(background)===1)!==excluded,
        'automatic queue did not follow the exclusion');
      await matches(base,'exclude '+excluded);
    }
    assert(!background.automatic.has(1)&&!layerDrafts(true).length,'paused cache used for saving');
    toggleIndex();
    await waitForUI(()=>background.automatic.has(1)&&state.hits.some(h=>h.ocr&&h.page===1),'index after resume');
    if(background.done.size<total())toggleIndex();
    await matches(active,'automatic');
    await rpc('pdf_ocr',{pages:[1],mode:'manual'});
    await rpc('pdf_ocr_clear',{page:1});
    await matches(active,'automatic after clear');
    await rpc('pdf_ocr_exclude',{page:1,excluded:false});
    resetSearch();
    await testStage('bridge inspect, manual, clear, exclusion and automatic search agree');
  }
  await openDoc(); // identical file and revision in a different real tab
  const other=activeTab;
  assert(other!==tab&&other.state.doc.rev===rev,'second tab');
  await rotate(false);
  assert(state.doc.rev===rev&&other.state.doc.rev===rev,'edited wrong tab');
  await showTab(tab);
  edit.changed=true;
  await rotate(false);
  assert(edit.changed&&state.doc.rev===rev,'uncommitted input discarded');
  edit.changed=false;
  await busy('競合を確認しています…',()=>rotate(false));
  await testStage('bridge denied inactive tab, draft and busy');
  await rpc('pdf_info');
  const {w,h}=size(1);
  await rotate();
  assert(state.doc.dirty&&state.doc.undo&&state.doc.rev!==rev&&Math.abs(size(1).w-h)<.1&&
    Math.abs(size(1).h-w)<.1&&!other.state.doc.dirty,'rotation not reflected in original tab');
  await shot('gui-bridge-rotation');
  await rpc('pdf_undo');assert(state.doc.rev===rev&&state.doc.redo,'remote undo');
  await rpc('pdf_redo');assert(state.doc.rev!==rev&&state.doc.undo,'remote redo');
  await mutate('undo'); // real GUI undo changes the target revision
  await rotate(false);
  assert(state.doc.rev===rev&&!state.doc.dirty,'stale revision accepted');
  await rpc('pdf_info');
  excludedAuto.add(1); // a draft-only change leaves worker.rev untouched
  await rotate(false);
  assert(state.doc.rev===rev&&excludedAuto.has(1),'stale OCR draft accepted');
  await rpc('pdf_info');
  await rpc('pdf_ocr_exclude',{page:1,excluded:false});
  assert(!excludedAuto.has(1),'draft exclusion UI not updated');
  await testStage('bridge undo, redo, manual edits and draft conflicts');

  const count=total();
  if(count<10000){
    const display=render;
    let failed=false;
    render=async(...args)=>{
      if(tab.bridgeBusy&&!failed){failed=true;throw new Error('injected preview error')}
      return display(...args);
    };
    try{await rpc('pdf_page_edit',{action:'blank',pages:[1],at:count+1})}
    finally{render=display}
    assert(failed&&tab.bridgePreviewFailed&&total()===count+1&&state.page===count+1,
      'preview failure lost accepted insert');
    await rpc('pdf_undo');
    assert(total()===count&&state.doc.rev===rev,'undo failed insert preview');
  }
  if(count>1){
    await rpc('pdf_page_edit',{action:'move',pages:[1],at:count});
    assert(state.page===count,'move did not follow target page');
    await rpc('pdf_undo');
  }
  await go(1);
  if(points()[0]>170&&points()[1]>55){
    await rpc('pdf_text_edit',{page:1,action:'add',text:'MCP CHECK',bbox:[20,20,160,45]});
    assert(state.doc.rev!==rev&&state.doc.undo,'text edit did not commit');
    await rpc('pdf_undo');
  }
  await testStage('bridge accepted edits survive preview failure');
  await rpc('pdf_ocr',{pages:[1],mode:'manual'});
  assert(ocr.pages.has(1)&&!ocr.applied,'remote OCR draft missing');
  await rpc('pdf_ocr_list',{page:1});
  const line=ocr.flat.find(l=>canAddOCR(l)&&l.text.trim());
  if(line){
    const correction='MCP OCR CHECK';
    await rpc('pdf_ocr_correct',{page:1,index:line.index,text:correction});
    assert(line.text===correction&&line.bridgeEdited,'OCR correction not displayed');
    await rpc('pdf_ocr_apply');
    await rpc('pdf_undo');
    assert(ocr.flat.some(l=>l.text===correction&&l.bridgeEdited),'undo lost corrected draft');
    await rpc('pdf_redo');
    await rpc('pdf_undo');
    await testStage('bridge corrected OCR undo and redo');
  }
  await rpc('pdf_ocr_clear',{page:1});
  assert(!ocr.pages.has(1)&&excludedAuto.has(1),'remote OCR clear did not persist');
  await rpc('pdf_close');
  assert(state.doc&&guiShare?.tab===tab&&!tab.closed,'detach closed the tab');
  await native('close');
  clearDocument();
  await rpc('pdf_attach_gui',{code},false);
  assert(!guiShare&&other.state.doc.rev===rev,'closed tab grant still active');
  await testStage('bridge OCR, detach and tab-close revoke');
}
