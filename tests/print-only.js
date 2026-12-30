// Run exclusively with tests/print-fixtures.py. The test build switches to
// a memory consumer before it can open a GDI device in these cases.
async function checkPrintJob(assert,shot){
  const sample=stem(),d=state.doc;
  const enabled=act=>!findButton(act).disabled;
  const protectedShot=async label=>{
    const bar=$('printOnlyBar');
    assert(bar.scrollWidth<=bar.clientWidth+1,'print banner overflow '+label);
    if(state.mode==='print'){
      assert($('printSummary').getBoundingClientRect().bottom<=findButton('printNow').getBoundingClientRect().top+1,'summary under print button');
    }
    await shot(label);
  };
  const denied=async(op,body={})=>{
    try{await request(op,body)}catch{return}
    throw new Error('protected operation accepted '+op);
  };
  assert(total()===3&&d.protected&&!d.dirty&&!d.undo&&!d.redo&&!d.temporary,'expected synthetic protected input');
  assert(['blocked','print','copy','pages','content','note','all'].includes(sample),'unknown fixture');
  const content=['content','all'].includes(sample),note=['note','all'].includes(sample),pages=['pages','all'].includes(sample);
  assert(d.printOnly===(sample!=='blocked')&&d.printOnly===enabled('print'),'print flag');
  assert(enabled('text')===(content||note)&&enabled('image')===content&&enabled('pages')===pages,'mode permissions');
  assert(enabled('search')===['copy','all'].includes(sample),'copy permission');
  assert(!enabled('save')&&!enabled('convert')&&!background,'no save, convert or automatic OCR');
  assert($('printOnlyBar').hidden===!d.printOnly,'banner state');
  for(const op of ['save','compress','prepareExport','textFile'])await denied(op);
  await denied('searchText',{scan:1,page:1});
  await denied('endSearch',{scan:1});
  await denied('pages',{action:'extract',pages:[1]});
  await denied('pages',{action:'crop',pages:[1],margins:[0,0,0,0]});
  await denied('print',{queue:'Microsoft Print to PDF',options:{mode:'single'}});
  const line={page:1,visible:true,bbox:[40,300,280,330],text:'TEST'};
  if(!note)await denied('printNote',{lines:[line]});
  if(!content){
    await denied('overlay',{lines:[line]});
    await denied('editBounds');await denied('imageBoxes');
  }
  if(!pages)await denied('pages',{action:'rotate',pages:[1],angle:90});
  if(!d.extract)await denied('content');
  if(sample==='blocked'){
    await denied('plan',{options:{mode:'single'}});
    await changeMode('print');assert(state.mode==='read','entered print');
    await shot('blocked');await closeDoc();return;
  }
  const original=await raster(1,720);
  const clean=async()=>{
    assert(state.mode==='read'&&!state.drawer&&!printPlan&&!$('paper').children.length,'stale preview');
    assert(!state.doc.temporary&&!state.doc.dirty&&!state.doc.undo&&!state.doc.redo&&total()===3,'stale history');
    assert(!$('query').value&&!$('replaceTo').value&&!$('objectText').value&&!$('printRange').value,'retained input');
    assert(!edit.item&&!edit.changed&&!edit.items.length&&!edit.images&&!ocr.flat.length&&$('draftStatus').hidden,'draft objects');
    assert(await raster(1,720)===original,'original page did not return');
  };
  const addNote=async(pending=false)=>{
    await changeMode('text');
    const page=state.page,unmarked=await raster(page,720);
    if(content)await actions.addNote();
    assert(edit.note&&edit.action==='add'&&$('textList').hidden&&$('whiteBg').disabled,'stamp mode');
    dragEdit({start:[55,202],mode:'new'},[280,235]);
    $('fontColor').value='#b5102c';
    $('objectText').value='印刷用　確認見本';
    $('objectText').dispatchEvent(new Event('input'));
    assert(!findButton('applyObj').disabled&&edit.changed,'note not actionable');
    if(pending)return;
    await actions.applyObj();
    assert(state.doc.temporary&&!state.doc.dirty&&state.doc.undo&&await raster(page,720)!==unmarked,'stamp not printed');
  };
  const send=async queue=>{
    await changeMode('print');
    const sel=$('printer');
    sel.disabled=false;sel.add(new Option(queue,queue,true,true));sel.value=queue;
    await replan();
    assert(sel.value===queue&&enabled('printNow'),'missing memory test sink');
    return printNow();
  };
  if(state.settings.test==='print-dialog'){
    await addNote();
    const result=await send('確認用（送信なし）');
    assert(result.cancelled&&!result.printed,'confirmation was not cancelled');
    await clean();await closeDoc();return;
  }
  if(sample==='note'){
    await changeMode('text');
    assert(!findButton('changeText').offsetWidth&&!findButton('replaceMode').offsetWidth,'note allows content');
    await addNote();await protectedShot('stamp');
    await actions.undo();assert(state.doc.redo&&!state.doc.temporary&&await raster(1,720)===original,'undo stamp');
    await actions.redo();assert(state.doc.temporary&&await raster(1,720)!==original,'redo stamp');
  }
  if(content){
    await changeMode('text');
    assert(!edit.note&&edit.items.length>0&&edit.item&&edit.box,'no editable boxes');
    if(!d.extract){
      assert(!edit.item.text&&!$('objectText').value&&!$('textList').textContent.includes('ORIGINAL'),'copied protected text');
      assert(!enabled('replaceMode')&&findButton('copyObj').hidden,'copy or replace');
      await protectedShot('boxes');
    }
    $('objectText').value='印刷見本';$('objectText').dispatchEvent(new Event('input'));
    await applyObj();assert(state.doc.temporary&&await raster(1,720)!==original,'no text change');
    await changeMode('image');
    assert($('pictureModes').hidden&&edit.items.length===1&&$('imageForm').querySelector('[data-act=copyObj]').hidden,'picture tools');
    const before=await raster(1,720);
    updateBox('image',1,370);
    await applyObj();assert(await raster(1,720)!==before,'image did not move');
    await protectedShot('picture');
  }
  if(pages){
    await changeMode('pages');
    assert(all('#pages details').every(item=>item.hidden)&&findButton('extract').hidden,'extract or crop');
    await actions.rotateRight();assert(size().w>size().h,'rotation');
    await actions.blank();assert(total()===4,'insertion');
    await actions.moveAhead();await protectedShot('pages');
  }
  await actions.previewJob();
  assert(state.mode==='print'&&printPlan&&$('paper').children.length,'no print preview');
  assert(!all('#printer option').some(o=>/pdf|xps|onenote/i.test(o.value)),'file printer');
  assert(!enabled('printNow')===!$('printer').value,'print button state');
  assert(!enabled('undo')&&!enabled('redo'),'stale plan controls');
  await protectedShot('preview');
  $('printMode').value='single';await printRange('3,1');
  assert(printPlan.faces.map(f=>f[0]).join(',')==='3,1','range order');
  await go(1);assert(face===1,'thumbnail did not select sheet for page 1');
  await go(3);assert(face===0,'thumbnail did not select sheet for page 3');
  await actions.discardJob();await clean();
  if(sample==='all'){
    await addNote(true);
    const transition=actions.previewJob();
    await paint();
    assert($('dialog').open,'unapplied edits dropped');
    $('dialog').querySelector('.choices button:last-child').click();
    await transition;
    assert(state.doc.temporary&&state.mode==='print','pending note lost');
    assert(printPlan.faces[face].includes(state.page),'preview missed the annotated page');
    actions.theme();await protectedShot('preview-dark');actions.theme();
    const result=await send('test-finish');
    assert(result.printed&&!result.cancelled&&!result.error,'stream failed');await clean();

    await addNote();
    const printing=send('test-stop');
    const until=performance.now()+10000;
    while(!$('busyText').textContent.startsWith('印刷中')&&performance.now()<until)await sleep(30);
    assert(state.cmd?.print,'did not enter print stream');
    cancelTask();
    const stopped=await printing;
    assert(stopped.cancelled&&!stopped.printed&&!stopped.error,'cancel lost');await clean();

    await addNote();
    const closing=send('test-stop');
    for(let i=0;i<300&&!$('busyText').textContent.startsWith('印刷中');i++)await sleep(25);
    assert(state.cmd?.print,'no active job to close');
    await dispatch('closeFile');
    const closed=await closing;
    assert(closed.cancelled&&!state.doc&&!printPlan&&!$('paper').children.length,'close during print');
    await openDoc();await clean();

    await addNote();
    let failed=false;
    try{await send('test-error')}catch(e){failed=e.message.includes('test driver error')}
    assert(failed,'lost print failure');await clean();

    await addNote();await actions.previewJob();
    const rev=state.doc.rev;
    findButton('discardJob').dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true,cancelable:true}));
    for(let i=0;i<150&&state.doc.rev===rev;i++)await sleep(30);
    await clean();

    await addNote();await actions.undo();assert(state.doc.redo,'missing redo');
    await actions.discardJob();await clean();
    await addNote();await openDoc();
    const copy=activeTab;
    assert(copy!==tab&&copy.state.doc.printOnly&&!copy.state.doc.temporary,'new print-only tab not clean');
    await copy.dispatch('closeFile');
    assert(activeTab===tab&&state.doc.temporary&&await raster(1,720)!==original,'lost temporary print edit on open');
    await actions.discardJob();await clean();
    await addNote(true);
    const probe='session-check-'+Date.now()+'-'+Math.random().toString(36).slice(2);
    await testStage('probe-'+probe);
    $('objectText').value=probe;$('objectText').dispatchEvent(new Event('input'));
    await actions.applyObj();await changeMode('print');await closeDoc();
    assert(!state.doc&&!images.size&&!reads.size&&!edit.items.length&&!printPlan&&!$('paper').children.length&&!$('objectText').value,'data retained after close');
    await openDoc();await clean();await protectedShot('restored');
    await testStage('closed-and-reopened-without-cache');
  }else if(sample==='print'){
    const result=await send('test-finish');assert(result.printed,'low quality stream');await clean();
  }
  await closeDoc();
  assert(!state.doc&&$('printOnlyBar').hidden&&!$('stage').childElementCount,'close failed');
}
