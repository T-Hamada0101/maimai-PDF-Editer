// Runs only in an instrumented WebView. No printer, clipboard or real file dialogs.
function keyPress(target,key,options={}){
  target.dispatchEvent(new KeyboardEvent('keydown',{key,bubbles:true,cancelable:true,...options}));
}
async function waitForUI(ready,label,timeout=12000){
  const start=performance.now();
  while(!ready()){
    if(performance.now()-start>timeout)throw new Error('timeout '+label);
    await sleep(20);
  }
}
// Check the visible images against a fresh, independent request to PDFium,
// including after renumbering and history traversal. Count only UI renders.
async function checkGridEdits(assert,shot){
  assert(total()===8&&editable(),'expected the eight-page BAL manual');
  if(!background.paused)toggleIndex();
  const grid=$('grid'),rail=$('thumbs'),send=native,calls=[];
  native=(op,body={},files)=>{
    if(op==='render'&&body.edge===THUMB_EDGE)calls.push(body.page);
    return send(op,body,files);
  };
  const ready=async()=>{
    await paint();
    await waitForUI(()=>!thumbBusy&&!thumbQueue.size&&
      all('.thumb',grid).every(t=>t.querySelector('img')?.naturalWidth),'loaded grid');
  };
  const verify=async(label,expected)=>{
    await ready();
    assert(calls.sort((a,b)=>a-b).join()===expected.join(),label+' renders '+calls);
    calls.length=0;
    for(const n of allPages()){
      const url=await send('render',{page:n,rev:state.doc.rev,color:true,edge:THUMB_EDGE});
      const tile=root=>root.querySelector('[data-page="'+n+'"] img');
      assert(tile(grid)?.src===url,label+' wrong grid image '+n);
      if(tile(rail))assert(tile(rail).src===url,label+' wrong rail image '+n);
    }
    await testStage('grid verified '+label+' rendered '+expected.length);
  };
  try{
    await changeMode('pages');await ready();calls.length=0;
    const height=grid.querySelector('.thumb').offsetHeight;
    await actions.zoomOut();await ready();
    assert(grid.querySelector('.thumb').offsetHeight<height,'smaller thumbnails');
    await actions.actual();await actions.zoomIn();await ready();
    assert(grid.querySelector('.thumb').offsetHeight>height,'larger thumbnails');
    await actions.actual();
    await verify('size changes',[]);
    await setPages([2,4]);await actions.rotateRight();
    await verify('rotation',[2,4]);
    await shot('grid-rotation');
    await actions.undo();await verify('undo',[]);
    await actions.redo();await verify('redo',[]);
    await setPages([2,4]);await movePages(5);await verify('move',[]);
    await setPages([1,6]);await pageEdit('delete');await verify('delete',[]);
    await setPages([2]);await actions.blank();await verify('blank',[3]);
    await setPages([1,4]);await pageEdit('split',{vertical:true,fraction:.5,reverse:false});
    await verify('split',[1,2,5,6]);
    await setPages([3]);await pageEdit('crop',{margins:[4,4,4,4]});await verify('crop',[3]);
    while(state.doc.undo)await actions.undo();
    await verify('restored',[]);
    await closeDoc();
    assert(!thumbHistory.size&&!thumbnails.size&&!thumbBytes&&!thumbIds.length&&!thumbTasks.size,'thumbnail cache after close');
  }finally{native=send}
}
// Compare the independent readers with the original worker, then deliberately
// request a missing lane during a scroll. This must work on low-memory PCs too.
async function checkGridReaders(assert){
  assert(total()>=100&&editable(),'expected the catalog');
  if(!background.paused)toggleIndex();
  const grid=$('grid'),send=native,parallel=new Set();
  let fail=false,miss=0,retried=false,released=false;
  native=async(op,body={},files)=>{
    if(op==='thumbnailReaders'){
      const count=await send(op,body,files);
      if(!body.enable)released=true;
      return fail&&body.enable?Math.max(1,count):count;
    }
    if(op==='render'&&body.edge===THUMB_EDGE){
      if(body.thumbReader!=null){
        if(fail&&!miss){
          miss=body.page;
          return send(op,{...body,thumbReader:99},files);
        }
        parallel.add(body.page);
      }else if(body.page===miss)retried=true;
    }
    return send(op,body,files);
  };
  const ready=async n=>{
    await waitForUI(()=>grid.querySelector('[data-page="'+n+'"] img')?.naturalWidth&&
      !thumbBusy&&!thumbQueue.size&&!thumbTimer,'catalog thumbnails '+n,45000);
  };
  const compare=async n=>{
    const expected=await send('render',{page:n,rev:state.doc.rev,color:true,edge:THUMB_EDGE});
    assert(grid.querySelector('[data-page="'+n+'"] img')?.src===expected,'different catalog tile '+n);
  };
  try{
    await changeMode('pages');await ready(1);
    for(const n of [...parallel].slice(0,3))await compare(n);
    if(readerGroup?.count)await waitForUI(()=>released&&!readerGroup,'idle reader release');
    else releaseThumbReaders();
    await testStage('grid verified '+parallel.size+' parallel tiles, idle release '+released);
    released=false;fail=true;grid.scrollTop=grid.scrollHeight;await ready(total());
    assert(miss&&retried,'missing thumbnail did not fall back to main worker');
    await compare(miss);
    await waitForUI(()=>released&&!readerGroup,'idle release after thumbnail fallback');
    assert(state.page===1&&!state.doc.dirty,'fallback changed active document');
    await closeDoc();
    assert(!readerGroup&&!thumbTasks.size&&!thumbnails.size,'readers still active after close');
    await testStage('grid verified thumbnail fallback at page '+miss);
  }finally{native=send}
}
async function checkInteraction(assert,shot){
  assert(editable()&&total()===141,'expected catalog');
  if(!background.paused)toggleIndex();
  const field=$('query'),grid=$('grid'),send=native;
  const active=n=>state.page===n&&layer(n)?.parentNode.querySelector('img')?.naturalWidth;
  const events=[];
  native=(op,body={},files)=>{
    if(['content','imageBoxes','objectBoxes','figureBoxes','render'].includes(op))events.push([op,body.page,body.edge]);
    return send(op,body,files);
  };
  try{
    await waitForUI(()=>!thumbBusy&&!thumbQueue.size,'loaded thumbnails');
    await go(4);await zoom(1.4,-85,-100);
    const before=viewPosition();
    field.value='グレーチング';field.focus();await search();
    assert(state.page===7&&state.hit?.page===7,'first catalog match on page 7');
    assert(field.scrollWidth<=field.clientWidth+1&&$('bar').scrollWidth<=$('bar').clientWidth+1,'query or toolbar clipped');
    assert(foldSearch($('results').querySelector('.on mark')?.textContent||'')==='グレーチング','matched excerpt missing');
    assert(document.activeElement===field&&!findButton('viewBack').disabled,'history or search focus');
    await shot('search-jump');
    keyPress(field,'ArrowLeft',{altKey:true});
    await waitForUI(()=>active(4),'history back');
    assert($('results').hidden&&state.x===before.x&&state.y===before.y&&Math.abs(state.zoom-before.zoom)<.001,'view not restored');
    findButton('viewForward').click();await waitForUI(()=>active(7)&&layer()?.querySelector('.hit'),'history forward with match');
    await showHit(state.hits.findIndex(h=>h.page===8));
    assert(active(8)&&state.hit.page===8,'second search page');
    await visit(-1);
    assert(active(7)&&state.hit===state.hits[0]&&state.hitIndex===0&&layer().querySelector('.hit'),'lost prior match');
    findButton('clearQuery').click();
    assert(!searchJob&&!field.value&&!layer()?.querySelector('.hit')&&document.activeElement===field,'clear search');
    await visit(1);
    assert(active(8)&&!state.hit&&!layer().querySelector('.hit'),'cleared search reappeared from history');
    await visit(-1);
    await visit(-1);await go(6);
    assert(findButton('viewForward').disabled,'wrong forward branch');
    await fit('page');
    const zoomButton=findButton('quickZoom'),menu=$('menu');
    zoomButton.click();
    const footer=zoomButton.closest('footer');
    assert(!menu.hidden&&menu.querySelector('.on')?.dataset.act==='fitPage','zoom menu fit indicator');
    assert(menu.getBoundingClientRect().bottom<=zoomButton.getBoundingClientRect().top&&
      footer.scrollWidth<=footer.clientWidth+1,'zoom menu or footer clipped');
    await shot('zoom-menu');
    menu.querySelector('[data-percent="125"]').click();
    await waitForUI(()=>active(6)&&state.fit==='manual'&&!reads.size,'preset zoom');
    assert($('scale').textContent==='125%'&&Math.abs(state.zoom-1.25)<.001,'wrong zoom preset');
    zoomButton.click();
    assert(menu.querySelector('.on')?.dataset.percent==='125','zoom selection not marked');
    keyPress(document.activeElement,'Escape');
    assert(menu.hidden&&document.activeElement===zoomButton,'zoom menu keyboard restore');
    $('scale').click();
    await waitForUI(()=>active(6)&&state.fit==='page','fit from percent');
    await changeMode('pages');
    const sizeButtons=all('#gridSizes button');
    for(const i of [0,2,1]){
      sizeButtons[i].click();await paint();
      assert(gridZoom===i-1&&sizeButtons[i].getAttribute('aria-pressed')==='true','thumbnail size control');
    }
    await waitForUI(()=>!thumbBusy&&!thumbQueue.size,'end of grid burst',30000);
    const toolbar=grid.previousElementSibling;
    assert(toolbar.scrollWidth<=toolbar.clientWidth+1&&grid.scrollWidth<=grid.clientWidth+1,'grid toolbar overflow');
    await shot('organizer');
    grid.querySelector('.thumb.current').dispatchEvent(new MouseEvent('dblclick',{bubbles:true}));
    await waitForUI(()=>state.mode==='read'&&active(6),'open current thumbnail');
    await changeMode('pages');
    const selected=grid.querySelector('.thumb.current');
    selected.focus();keyPress(selected,'Enter');
    await waitForUI(()=>state.mode==='read'&&active(6),'open thumbnail from keyboard');
    await changeMode('image');await pictures.badges;
    const original=edit.images.all.length;
    await changeMode('text');const originalText=state.content.text;
    events.length=0;
    await changeMode('image');await pictures.badges;
    assert(edit.images.all.length===original,'image bounds changed');
    await changeMode('text');
    assert(state.content.text===originalText,'text bounds changed');
    const selection=await pageData('content',{page:6,selection:true});
    assert(selection.text===originalText&&selection.boxes===state.content.boxes&&!selection.objects.length,'selection must reuse character bounds only');
    assert(!events.length,'unnecessary repeat work '+JSON.stringify(events));
    assert(pageDetails.size<=16&&detailUnits<=24000,'detail budget');
    await changeMode('read');await fit('page');
    events.length=0;
    const v=$('viewport'),box=v.getBoundingClientRect(),warm=new Set(images.keys());
    const steps=8;
    for(let i=0;i<steps;i++){
      v.dispatchEvent(new WheelEvent('wheel',{deltaY:-120,bubbles:true,cancelable:true,
        clientX:box.left+box.width*.6,clientY:box.top+box.height*.4}));
    }
    assert($('stage').style.transform.includes('scale('),'no live wheel feedback');
    await waitForUI(()=>!$('stage').style.transform.includes('scale(')&&!reads.size&&active(6),'finished wheel');
    const picture=layer(6).parentNode.querySelector('img');
    const target=Math.max(...points(6))*state.zoom*96/72*Math.max(1.5,devicePixelRatio);
    const {rounded}=rasterKey(6,target,true);
    assert(Math.max(picture.naturalWidth,picture.naturalHeight)>=rounded,'wheel stayed at preview resolution');
    const expected=warm.has(picture.dataset.raster)?0:1;
    assert(events.filter(([op])=>op==='render').length===expected,'wheel did not reuse the available raster');
    await fit('page');await go(15);
    events.length=0;
    for(let i=0;i<7;i++){keyPress(v,'PageDown');await paint()}
    await waitForUI(()=>active(22)&&!reads.size,'PageDown final frame');
    const rendered=events.filter(([op,,edge])=>op==='render'&&edge!==THUMB_EDGE).map(([,page])=>page);
    assert(rendered.join()==='22','unexpected PageDown renders '+rendered);
    await testStage('PageDown rendered '+rendered);
    await changeMode('pages');await actions.rotateRight();
    assert(!priorViews.length&&!nextViews.length&&!pageDetails.size,'stale revision data');
    await actions.undo();await closeDoc();
    assert(!state.doc&&!priorViews.length&&!nextViews.length&&!pageDetails.size&&!pendingDetails.size&&!detailUnits,'stale session data');
    await testStage('interaction passed');
  }finally{native=send}
}
async function checkNavigation(assert,shot){
  assert(editable()&&background,'editable test document required');
  if(!background.paused)toggleIndex();
  const active=n=>state.page===n&&layer(n)?.parentElement.querySelector('img')?.naturalWidth;
  const visible=(parent,child)=>{
    const outer=parent.getBoundingClientRect(),inner=child.getBoundingClientRect();
    return inner.top>=outer.top-2&&inner.bottom<=outer.bottom+2;
  };
  if(state.settings.test==='large-pages'){
    assert(total()>500,'expected a long test document');
    await go(total());
    await waitForUI(()=>$('thumbs').querySelector('.current img')?.naturalWidth,'thumbnail at end');
    await changeMode('pages');
    for(const n of [total(),1,223,11,total()-1,5,87,total()]){
      await go(n);
      for(const id of ['grid','thumbs']){
        const root=$(id),t=root.querySelector('.current');
        assert(t&&Number(t.dataset.page)===n&&visible(root,t),'offscreen active thumbnail '+id+' '+n);
        assert(root.querySelectorAll('.thumb').length<100,'unbounded '+id);
      }
    }
    await go(total()-5,{shiftKey:true});
    assert(state.pages.size===6&&sortedSelection().at(-1)===total(),'range across list end');
    await actions.selectAll();
    assert(state.pages.size===total()&&findButton('deletePages').disabled,'select all/delete guard');
    await go(2);await go(4,{ctrlKey:true});
    assert(sortedSelection().join()==='2,4','multi-select');
    const grid=$('grid'),rail=$('thumbs');
    grid.scrollTop=grid.scrollHeight;rail.scrollTop=rail.scrollHeight/2;
    await waitForUI(()=>grid.querySelector('[data-page="'+total()+'"]')&&rail.querySelector('[data-page="'+Math.ceil(total()/2)+'"]'),'independent list scroll');
    assert(state.page===4&&state.pages.size===2,'scroll changed selection');
    await go(1);await waitForUI(()=>!thumbBusy&&!thumbQueue.size,'stale thumbnail queue');
    assert(images.size<=96&&(imageBytes<=32*1024*1024||images.size===1),'raster memory limit');
    await shot('large-grid');
    const sample=await request('content',{page:1,detail:false});
    const fixture=sample.text.trim().match(/^(.*Test Page )1$/);
    if(fixture){
      const start=performance.now();
      $('query').value=fixture[1]+total();await search();
      assert(!searchJob.error&&nativeText.size===total()&&state.hits.length===1&&state.hit.page===total(),'final numbered page');
      for(const [number,item] of nativeText)assert(item.text.trim()===fixture[1]+number,'wrong batch offset '+number);
      await testStage('numbered document search '+Math.round(performance.now()-start)+' ms, '+nativeText.size+' pages');
    }
  }else if(state.settings.test==='search-catalog'){
    assert(total()===141,'expected 141-page catalog');
    const field=$('query');
    field.value='pdf-no-match-1742';field.focus();
    const first=search();
    await waitForUI(()=>nativeText.size>2,'initial scan');
    actions.closeSearch();await first;
    assert(!searchJob&&!state.hits.length&&$('results').hidden,'cancelled search returned');
    field.value='グレーチング';await search();
    assert(!searchJob.error&&state.hits.some(h=>h.page===8)&&layer().querySelector('.hit'),'missing catalog match');
    assert(nativeText.size===total()&&document.activeElement===field,'missing cache or search focus');
    const order=state.hits.map(h=>[h.page,h.start,h.end]).join();
    // Compare every page to the single authoritative document worker.
    for(const page of allPages()){
      const original=await request('content',{page,detail:false});
      assert(original.text===nativeText.get(page)?.text,'parallel text mismatch on page '+page);
    }
    actions.closeSearch();await search(-1);
    assert(state.hitIndex===state.hits.length-1&&order===state.hits.map(h=>[h.page,h.start,h.end]).join(),'backward search or hit ordering');
    await shot('catalog-search');
    actions.closeSearch();
    await go(8);
    if(state.hand)await actions.hand();
    const selection=state.content;
    assert(selection.selection&&!selection.objects.length&&selection.boxes.length>0,'selection inspected edit objects');
    const span=layer().querySelector('.textLayer span');
    field.value='文';field.dispatchEvent(new Event('input'));
    assert(span?.isConnected,'typing rebuilt the text layer');
    await changeMode('text');
    assert(!state.content.selection&&state.content.objects.length>0&&selection.text===state.content.text&&
      JSON.stringify(selection.boxes)===JSON.stringify(state.content.boxes),'editor and selection coordinates differ');
    await testStage('verified all '+nativeText.size+' pages in order');
    // Closing a tab while read-ahead is active cannot repopulate its index.
    await changeMode('read');forgetText();
    field.value='pdf-close-during-scan';
    const closing=search();
    await waitForUI(()=>nativeText.size>20,'active text readers');
    await closeDoc();await closing;
    assert(!state.doc&&!searchJob&&!nativeText.size&&!pageDetails.size,'closed tab retained search data');
    return;
  }else{
    assert(total()===8,'expected 8-page manual');
    const field=$('pageNo'),menu=$('menu'),q=$('query');
    const matches=(text,key)=>findRange({text,folded:foldSearch(text)},foldSearch(key));
    for(const [text,key,start,end] of [['ＡＢ Ｃｶﾞ', 'cガ',3,6],['㍻ 𠮷田','平成𠮷',0,4],['です','デ',-1,-1],['です','で',0,2],
      ['ㄱㅏkeyword','key',2,5],['가keyword','key',2,5],['각keyword','key',2,5],['ㄱㅏ','가',0,2]]){
      const [hit]=matches(text,key);
      assert((hit?.start??-1)===start&&(hit?.end??-1)===end,'normalization or UTF-16 offsets');
      const [shared]=await request('searchHits',{page:1,text,term:key,limit:1});
      assert((shared?.start??-1)===start&&(shared?.end??-1)===end&&
        shared?.display===hit?.display&&shared?.markStart===hit?.markStart&&shared?.markEnd===hit?.markEnd,
        'native and local search offsets or excerpts disagree');
    }
    keyPress($('viewport'),'F10');
    assert(!menu.hidden&&menu.contains(document.activeElement)&&$('menuButton').getAttribute('aria-expanded')==='true','menu keyboard');
    keyPress(document.activeElement,'ArrowUp');
    assert(document.activeElement.dataset.act==='quit','menu wrap');
    keyPress(document.activeElement,'Escape');
    assert(menu.hidden&&document.activeElement===$('menuButton'),'menu restore');
    keyPress(document.activeElement,'F1');await paint();
    const help=$('dialog');
    assert(help.open&&help.querySelector('.guideKeys')&&help.querySelector('.description').scrollWidth<=help.querySelector('.description').clientWidth+1,'help dialog');
    await shot('guide');help.querySelector('.choices button').click();await paint();
    keyPress(document.activeElement,'g',{ctrlKey:true});
    assert(document.activeElement===field,'page shortcut');
    field.value='４';keyPress(field,'Enter',{isComposing:true});
    assert(state.page===1&&document.activeElement===field,'IME changed page');
    field.dispatchEvent(new Event('change'));keyPress(field,'Enter');
    await waitForUI(()=>active(4),'full width page');
    field.focus();field.value='2';keyPress(field,'Escape');
    assert(state.page===4&&field.value==='4','cancelled page number');
    field.value='9';await jumpToPage();
    assert(state.page===4&&field.value==='4'&&!$('toast').hidden,'invalid page accepted');toast('');
    await Promise.all([8,2,5,3,6,1].map(n=>go(n)));
    await Promise.all([1.2,1.25,1.1,1.2].map(factor=>zoom(factor)));
    const img=layer().parentElement.querySelector('img');
    const s=paperSizes()[0],edge=Math.max(s.px,s.py)*Math.max(1.5,devicePixelRatio);
    assert(active(1)&&img.src===await raster(1,edge),'obsolete frame won');
    await fit('width');await actions.fit();
    assert(state.fit==='page'&&findButton('fit').title.includes('幅'),'fit toggle');
    const normal=await request('render',{page:4,edge:1280,color:true});
    const sharing=canSharePreview;
    try{
      canSharePreview=false;
      assert(normal===await request('render',{page:4,edge:1280,color:true}),'shared buffer differs from JSON');
    }finally{canSharePreview=sharing}
    const thumb=$('thumbs').querySelector('.current');thumb.focus();keyPress(thumb,'ArrowDown');
    await waitForUI(()=>active(2)&&document.activeElement===$('thumbs').querySelector('.current'),'keyboard thumbnail');
    q.value='pdf-no-match-1953';q.focus();await search();
    assert(!$('results').hidden&&q.getAttribute('aria-expanded')==='true','results not open');
    actions.home();
    assert($('results').hidden&&$('desk').hidden&&!$('resume').hidden&&$('resume').title===state.doc.file,'home retained search');
    await shot('resume');await actions.resume();actions.closeSearch();
    assert(active(2),'resume page');
    await changeMode('convert');
    const range=$('exportRange');
    range.value='1-2,5';range.dispatchEvent(new Event('input'));
    await go(6);assert(range.value==='1-2,5','page navigation widened export range');
    await changeMode('read');await changeMode('convert');
    assert(range.value==='1-2,5','switching modes widened export range');
    range.value='18';range.dispatchEvent(new Event('input'));
    assert(findButton('writeExport').disabled&&range.getAttribute('aria-invalid')==='true','invalid export range');
    await actions.exportAll();assert(!findButton('writeExport').disabled,'export range recovery');
    await changeMode('text');
    const scale=state.zoom;
    $('textList').dispatchEvent(new WheelEvent('wheel',{deltaY:100,bubbles:true,cancelable:true}));
    assert(scale===state.zoom,'side panel wheel changed zoom');
    await changeMode('pages');
    const otherCell=$('grid').querySelector('.cell[data-n="2"]');
    assert($('grid').querySelector('.cell:has(.current) .tools')&&all('.cell .tools',$('grid')).length<total(),'grid actions were not lazy');
    otherCell.dispatchEvent(new PointerEvent('pointerenter'));
    otherCell.querySelector('[data-act=deletePages]').click();
    await waitForUI(()=>help.open,'delete confirmation');
    help.querySelector('.choices button').click();await paint();
    assert(state.page===2&&!state.content&&!state.doc.dirty,'cancelled grid action retained another page text');
    await changeMode('text');
    await Promise.all([5,8,2,1,3,4].map(n=>go(n)));
    const data=await request('content',{page:4,detail:false});
    assert(state.content.text===data.text&&active(4),'stale text or raster after burst');
    await actions.addText();
    const input=$('objectText');
    input.value='破棄する下書き';input.dispatchEvent(new Event('input'));
    assert(tab.dirty&&editModified(),'draft marker missing');
    const cancelled=visit(-1);await waitForUI(()=>help.open,'back with draft');
    help.querySelector('.choices button').click();await cancelled;
    assert(tab.dirty&&state.page===4&&editModified(),'history lost draft');
    const accepted=visit(-1);await waitForUI(()=>help.open,'discard before going back');
    help.querySelector('.choices button:last-child').click();await accepted;
    assert(!tab.dirty&&!editModified()&&state.page===3,'discard left dirty tab or wrong page');
    await changeMode('pages');await go(1);await actions.rotateRight();
    await changeMode('text');await actions.addText();
    const draft=$('objectText');
    draft.value='入力中';draft.dispatchEvent(new Event('input'));
    const undoPending=actions.undo();await waitForUI(()=>help.open,'undo confirmation');
    help.querySelector('.choices button').click();await undoPending;
    assert(editModified()&&draft.value==='入力中'&&state.doc.undo&&!state.doc.redo,'undo lost draft');
    draft.value='';draft.dispatchEvent(new Event('input'));
    await changeMode('print');
    const rotated=printPlan.placements[0];
    await actions.undo();
    const restored=printPlan.placements[0];
    assert(rotated.w>rotated.h&&restored.w<restored.h,'stale print placement after undo');
    await go(3);
    assert(printPlan.faces[face].includes(3),'normal preview ignored thumbnail');
    await Promise.all([actions.nextFace(),actions.prevFace(),actions.nextFace()]);
    assert(all('#paper img').every(i=>i.complete&&i.naturalWidth),'latest print face missing');
    const stale=replan();
    $('copies').value='9';$('copies').dispatchEvent(new Event('input'));
    await stale;
    assert(findButton('printNow').disabled,'stale plan enabled print while typing');
    $('copies').value='1';await printRange('0');
    assert(!printPlan&&findButton('prevFace').disabled&&findButton('nextFace').disabled,'invalid print plan still active');
    await actions.nextFace();await actions.prevFace();await printRange('1-3');
    assert(printPlan?.faces.length&&$('paper').childElementCount,'print preview did not recover');
    const printing=startPrint();actions.home();await printing;await actions.resume();
    assert(printPlan?.faces.length&&$('paper').childElementCount,'lost print preview on resume');
    await changeMode('read');
    const pendingTurn=go(7);await closeDoc();await pendingTurn;
    assert(!state.doc&&!images.size&&!reads.size&&!imageBytes&&!thumbLists.length&&!visibleThumbs.size,'stale render after close');
    return;
  }
  assert(!state.doc.dirty&&!state.doc.undo,'navigation changed document');
  await closeDoc();
  assert(!searchJob&&!nativeText.size&&!textBytes&&!images.size&&!thumbLists.length,'retained document state');
}

// The bundled demo is image-only. Add our own visible text, then cross the
// crop and split edges with it. Exercise the form's validation and real undo.
async function checkClippedText(assert){
  await background.initial;
  if(!background.paused)toggleIndex();
  const [width]=points(),center=width/2;
  await mutate('overlay',{textEdit:{page:1,action:'add',text:'Alpha Beta',bbox:[center-80,50,center+80,72]}});
  await mutate('pages',{action:'crop',pages:[1],margins:[center,0,0,0]});
  await changeMode('text');
  const rows=async page=>(await request('content',{page})).objects;
  const apply=$('textForm').querySelector('[data-act=applyObj]');
  const input=value=>{
    $('objectText').value=value;$('objectText').dispatchEvent(new Event('input'));
    assert(!apply.disabled&&$('textBoundsWarning').hidden,'clipped source blocked by form');
  };
  const expected=edit.item.bbox[0];
  assert(expected<-79,'source must cross the crop edge');
  input('Edited');
  updateBox('text',0,expected-3);
  assert(apply.disabled&&!$('textBoundsWarning').hidden,'off-page destination accepted');
  actions.clearBox();input('Edited');
  await actions.applyObj();
  const edited=(await rows(1))[0];
  assert(edited.text==='Edited'&&Math.abs(edited.bbox[0]-expected)<.1,'text moved into view');
  await actions.undo();
  input('');
  const remove=actions.applyObj();
  await chooseSave('削除');await remove;
  assert(!(await rows(1)).length,'deletion left clipped text behind');
  await actions.undo();await actions.undo();
  await mutate('pages',{action:'split',pages:[1],vertical:true,reverse:false,fraction:.5});
  await actions.replaceMode();
  $('replaceFrom').value='Alpha';$('replaceTo').value='Omega';
  const batch=actions.replaceAll();
  await chooseSave('置換');await batch;
  for(const page of [1,2])assert((await rows(page))[0].text==='Omega Beta','split batch missed page '+page);
  await actions.undo();
  for(const page of [1,2])assert((await rows(page))[0].text==='Alpha Beta','split replacement undo '+page);
  await testStage('PASS clipped text form, crop, split, bulk edit and undo');
}
