// Use native file objects passed by the test host, then dispatch DOM drop
// events through the same WebView2 file-attachment path as Windows Explorer.
async function checkDocumentTabs(assert){
  const input=document.createElement('input');
  input.id='tabTestInput';input.type='file';input.multiple=true;input.hidden=true;
  document.body.append(input);
  await testStage('tab-files');
  const files=Array.from(input.files);
  input.remove();
  assert(files.length===4&&files.every(f=>f instanceof File),'expected four PDF files');
  const [manual,catalog,locked,invalid]=files;
  const visible=id=>document.getElementById(id);
  const shot=async name=>{await sleep(350);await testStage('capture-'+name)};
  const wait=async(condition,label)=>{
    await waitForUI(condition,label,25000);
    await paint();
  };
  const drop=async(...list)=>{
    const dataTransfer=new DataTransfer();
    for(const file of list)dataTransfer.items.add(file);
    const send=name=>document.dispatchEvent(new DragEvent(name,{dataTransfer,bubbles:true,cancelable:true}));
    send('dragover');assert(!visible('drag').hidden,'no drop target');
    send('drop');assert(visible('drag').hidden,'drop overlay remained');
    await wait(()=>!dropping&&!activeTab.state.cmd,'load '+list[0].name);
  };
  const same=async t=>{
    await wait(()=>activeTab===t&&!activeTab.state.cmd,'switch tab '+t.id);
    assert(t.select.getAttribute('aria-selected')==='true'&&tabList.querySelectorAll('[aria-selected=true]').length===1,'selection');
    assert(document.querySelectorAll('#editor').length===1&&t.root.isConnected,'inactive editor attached');
    const box=t.node.getBoundingClientRect(),strip=tabList.getBoundingClientRect();
    assert(box.left>=strip.left-1&&box.right<=strip.right+1,'active tab scrolled out of view');
    assert(header.scrollWidth<=header.clientWidth+1,'window controls clipped');
    assert(await testStage('tab-count')===openTabs.length,'worker count');
  };
  const cancelled=async expected=>{
    await wait(()=>visible('dialog').open,'discard prompt');
    assert(visible('dialogMessage').textContent.includes(expected),'wrong discard target');
    visible('dialog').querySelector('.choices button').click();await paint();
  };
  assert(state.doc.file===manual.name&&total()===8,'manual');
  if(!background.paused)toggleIndex();
  await go(4);await actions.rotateRight();
  assert(state.doc.undo&&state.doc.dirty&&size().w>size().h,'no dirty change');
  const rev=state.doc.rev,options=recognitionOptions(4,'mixed-v1');
  const result=await readOCR(options);
  assert(result.lines.length>0,'OCR setup');
  await changeMode('convert');await chooseFormat('pptx');await setExportRange('3-5');
  $('query').value='元の検索語';
  // The smoke-test picker returns the original PDF. Opening it a second
  // time must not reuse the first tab's dirty revision, undo history or OCR.
  const openCopy=async(trigger,label)=>{
    const count=openTabs.length;
    trigger();
    await wait(()=>activeTab!==tab&&activeTab.state.doc&&!activeTab.state.cmd,label);
    const copy=activeTab;
    await same(copy);
    assert(openTabs.length===count+1&&copy.state.doc.file===manual.name,label+' wrong document');
    assert(!copy.state.doc.dirty&&!copy.state.doc.undo&&copy.state.page===1,label+' reused history');
    assert(state.doc.dirty&&state.doc.rev===rev&&state.page===4,label+' lost original');
    await copy.dispatch('closeFile');await same(tab);
    assert(openTabs.length===count&&$('query').value==='元の検索語'&&$('exportRange').value==='3-5',label+' lost input');
  };
  await openCopy(()=>$('openButton').click(),'title open');
  await openCopy(()=>keyPress($('query'),'o',{ctrlKey:true}),'Ctrl+O');
  await actions.home();
  await openCopy(()=>$('welcome').querySelector('[data-act="open"]').click(),'home open');
  assert((await readOCR(options)).cached,'open lost in-memory OCR');
  await testStage('open controls preserved original tab');
  await drop(catalog);
  assert(openTabs.length===2&&activeTab!==tab&&!visible('dialog').open,'drop replaced dirty document');
  const second=activeTab;await same(second);
  assert(second.state.doc.file===catalog.name&&second.state.doc.sizes.length===141,'wrong second tab');
  assert(!second.state.doc.dirty&&!second.state.doc.undo&&!visible('query').value,'state leakage');
  assert(!tab.node.querySelector('.dirty').hidden,'missing unsaved marker');
  const page=visible('pageNo');page.value='5';page.dispatchEvent(new Event('change'));
  await wait(()=>second.state.page===5&&visible('stage').querySelector('[data-leaf="5"] img')?.naturalWidth,'catalog page');
  await second.dispatch('convert');
  await shot('tabs-catalog');
  tab.select.click();await same(tab);
  assert(state.page===4&&state.mode==='convert'&&state.doc.rev===rev&&format==='pptx','lost document state');
  assert($('query').value==='元の検索語'&&$('exportRange').value==='3-5'&&background.paused,'lost inputs or manual pause');
  assert((await readOCR(options)).cached,'lost in-memory OCR');
  await shot('tabs-original');
  keyPress(document.body,'Tab',{ctrlKey:true});await same(second);
  assert(second.state.mode==='convert'&&second.state.page===5,'catalog state lost');
  await second.dispatch('pages');
  const grid=visible('grid');
  for(const fraction of [.2,.85,.1,.75,.5,1]){
    grid.scrollTop=grid.scrollHeight*fraction;await paint();
  }
  await wait(()=>grid.querySelector('[data-page="141"]'),'last row of catalog');
  tab.select.click();await same(tab);
  assert(state.page===4&&state.doc.rev===rev,'background grid changed original tab');
  second.select.click();await same(second);
  await wait(()=>grid.querySelector('[data-page="141"] img')?.naturalWidth,'resume grid after tab switch');
  assert(second.state.page===5&&grid.scrollTop+grid.clientHeight>=grid.scrollHeight-2,'lost grid position');
  await second.dispatch('convert');
  await testStage('rapid grid scroll and tab resume passed');
  tab.close.click();await cancelled(manual.name);await same(second);
  const quitting=second.dispatch('quit');await cancelled(manual.name);await quitting;await same(second);
  await drop(invalid);
  await cancelled(invalid.name);await same(second);
  assert(openTabs.length===2&&state.doc.dirty,'failed drop changed tabs');
  await drop(manual,locked);
  assert(openTabs.length===4,'multiple drop');
  const third=openTabs[2],last=openTabs[3];await same(last);
  assert(last.state.doc.protected&&!visible('protection').hidden,'protection lost');
  assert(visible('bar').querySelector('[data-act="save"]').disabled,'protected save enabled');
  let denied=false;
  try{await last.native('prepareExport',{format:'txt',pages:[1]})}catch(e){denied=e.message.includes('保護')}
  assert(denied,'wrong native permissions');
  keyPress(document.body,'Tab',{ctrlKey:true,shiftKey:true});await same(third);
  assert(!third.state.doc.dirty&&third.state.doc.file===state.doc.file&&!third.state.doc.undo,'duplicate file shared edits');
  assert(!visible('bar').querySelector('[data-act="save"]').disabled,'stale protected flag');
  await third.dispatch('next');
  assert(third.state.page===2&&state.page===4,'page navigation crossed tabs');
  last.close.click();await wait(()=>openTabs.length===3,'close inactive');await same(third);
  keyPress(document.body,'w',{ctrlKey:true});await wait(()=>openTabs.length===2,'Ctrl+W');await same(second);
  second.close.click();await wait(()=>openTabs.length===1,'close adjacent');await same(tab);
  await actions.undo();
  assert(!state.doc.dirty&&state.doc.redo&&size().w<size().h,'lost original undo');
  await actions.redo();
  assert(state.doc.dirty&&size().w>size().h,'lost original redo');
  await actions.undo();
  await changeMode('text');await actions.addText();
  const field=$('objectText');field.value='未反映テスト';field.dispatchEvent(new Event('input'));
  assert(editModified()&&!tab.node.querySelector('.dirty').hidden,'pending edit setup');
  await drop(catalog);assert(openTabs.length===2,'pending input blocked drop');
  activeTab.close.click();await wait(()=>openTabs.length===1,'remove catalog');await same(tab);
  assert(editModified()&&$('objectText').value==='未反映テスト','unapplied text lost');
  tab.close.click();await cancelled(manual.name);
  field.value='';field.dispatchEvent(new Event('input'));
  await closeDoc();
  assert(!state.doc&&!images.size&&!ocr.pages.size&&tabRegion.hidden&&!$('welcome').hidden,'last close');
  assert(await testStage('tab-count')===0,'worker retained');
  await drop(manual);await same(tab);
  assert(state.page===1&&!state.doc.undo&&!state.doc.dirty,'first drop on home');
  assert(tab.select.title===manual.name,'name missing after reopening same PDF');
  // Repeated file names must still have independent controls. On the
  // smallest window the strip scrolls rather than covering the title buttons.
  await drop(manual,manual,manual,manual,manual);
  assert(openTabs.length===6,'bulk drop');
  const final=openTabs.at(-1);
  await same(final);
  if(innerWidth<1000){
    assert(!backTab.hidden&&!forwardTab.hidden&&tabList.scrollLeft>0,'tab overflow');
    for(const control of [backTab,forwardTab]){
      const glyph=control.querySelector('use');
      assert(glyph&&document.querySelector(glyph.getAttribute('href')),'missing scroll icon');
    }
    await shot('tabs-overflow');
    const right=tabList.scrollLeft;
    backTab.click();await wait(()=>tabList.scrollLeft<right&& !forwardTab.disabled,'scroll tabs left');
    forwardTab.click();await wait(()=>tabList.scrollLeft>=right-1,'scroll tabs right');
  }
  keyPress(final.select,'Home');await same(tab);
  assert(tabList.scrollLeft<=1,'first tab not revealed');
  keyPress(tab.select,'End');await same(final);
  const remaining=openTabs.slice(1);
  for(const target of remaining){
    target.close.click();await wait(()=>!openTabs.includes(target),'bulk close');
  }
  await same(tab);
  assert(backTab.hidden&&forwardTab.hidden,'overflow controls after close');
  await closeDoc();
  assert(await testStage('tab-count')===0,'sessions left after bulk close');
  await testStage('tabs passed, cache, draft, undo, protected, close and reopen');
}
