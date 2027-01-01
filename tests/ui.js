// Embedded only with --features ui-test. Uses real WebView2 and production
// commands. The opt-in virtual case is limited to Microsoft Print to PDF.
const testStage=stage=>native('test',{stage});
const reviewSteps=[];
const startupDialog=tab.id===1&&setInterval(()=>{
  if(!state.settings?.test)return;
  if(!['safety-review','safety-cancel'].includes(state.settings.test)||reviewSteps.length>=2){clearInterval(startupDialog);return}
  const dialog=$('dialog');
  if(!dialog.open)return;
  const choice=dialog.querySelector('.choices button:last-child');
  if(state.settings.test==='safety-cancel'){
    reviewSteps.push(dialog.querySelector('.description').textContent);
    clearInterval(startupDialog);dialog.querySelector('.choices button').click();return;
  }
  if(choice.textContent!==['詳細検査（推奨）','隔離したまま開く'][reviewSteps.length])return;
  reviewSteps.push(dialog.querySelector('.description').textContent);
  choice.click();
},50);
listen(window,'error',e=>testStage('fail:'+e.message+' line '+e.lineno));
listen(window,'unhandledrejection',e=>testStage('fail:unhandled '+String(e.reason)));
async function checkObjectRegion(assert,shot){
  const draw=findButton('drawFigure'),previous=edit.item;
  const copy=$('imageForm').querySelector('[data-act=copyObj]'),read=findButton('ocrImageArea');
  const clear=$('imageForm').querySelector('[data-act=clearBox]');
  const fields=all('input',$('imageGeometry'));
  const near=box=>edit.box?.every((v,i)=>Math.abs(v-box[i])<1);
  const drag=async(target,from,to)=>{
    const paper=layer().parentElement.getBoundingClientRect(),[w,h]=points();
    const event=(type,[x,y])=>{
      const [u,v]=visibleAngle(state.page)===90?[1-y/h,x/w]:[x/w,y/h];
      return new PointerEvent(type,{bubbles:true,button:0,clientX:paper.left+paper.width*u,clientY:paper.top+paper.height*v});
    };
    target.dispatchEvent(event('pointerdown',from));
    layer().dispatchEvent(event('pointerup',to));
    await sleep(20);
  };
  draw.click();
  assert(manualRegion()&&draw.getAttribute('aria-pressed')==='true'&&!edit.item&&!pickedRegion(),'start object region');
  assert(!layer().querySelector('.objectMap')&&copy.disabled&&read.disabled&&clear.disabled,'empty object region');
  await drag(layer(),[510,410],[230,220]);
  assert(near([230,220,510,410])&&!copy.disabled&&!read.disabled&&copy.offsetWidth&&read.offsetWidth,'reverse drag over objects');
  assert(layer().querySelectorAll('.picMark.selected.move .handle').length===4,'missing region handles');
  await drag(layer().querySelector('.selected.move'),[350,300],[360,310]);
  assert(near([240,230,520,420]),'move object region');
  await drag(layer().querySelector('.handle[data-corner="0"]'),[240,230],[232,220]);
  assert(near([232,220,520,420]),'resize object region');
  const box=[232,220,520,416];
  fields.forEach((field,i)=>{
    assert(!field.readOnly&&!field.disabled,'manual geometry disabled');
    field.value=[232,220,288,196][i];field.dispatchEvent(new Event('change'));
  });
  assert(pickedRegion()?.join()===box.join()&&!editModified()&&!state.doc.dirty,'manual geometry edited PDF');
  assert($('imageActions').hidden&&$('imageForm').querySelector('[data-act=applyObj]').hidden,'object mutations enabled');
  await shot('object-region');
  const send=native;
  let copied;
  native=async(op,body,files)=>{
    const result=await send(op,body,files);
    if(op==='areaCopy')copied={...body,...result};
    return result;
  };
  try{await actions.copyObj()}finally{native=send;toast('')}
  assert(copied?.page===6&&copied.bbox.join()===box.join()&&copied.w===1200&&copied.h===817,'wrong region copied');
  await actions.originalBounds();changeObjectFilter('path');
  await actions.visibleBounds();changeObjectFilter('all');
  await actions.pickFigures();await actions.pickObjects();
  assert(manualRegion()&&pickedRegion()?.join()===box.join()&&!edit.item,'object region lost when switching');
  clear.click();
  assert(manualRegion()&&!pickedRegion()&&copy.disabled&&read.disabled,'object region clear');
  await actions.turn();
  await drag(layer(),[232,220],[520,416]);
  assert(near(box)&&visibleAngle(6)===90,'rotated object region');
  state.angles.delete(6);await fit('page');
  draw.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true,cancelable:true}));
  assert(objectMode()&&!manualRegion()&&edit.item===previous&&fields[0].readOnly,'Esc lost object selection');
  assert(layer().querySelector('.objectMap')&&!editModified(),'failed to restore object map');
  draw.click();draw.click();
  assert(edit.item===previous&&!manualRegion(),'object region toggle');
  draw.click();await selectObj(edit.items[1]);
  assert(!manualRegion()&&edit.item===edit.items[1]&&fields[0].readOnly&&layer().querySelector('.objectMap'),'pick from list during region');
  await testStage('artwork object region drag, resize, copy '+copied.w+'x'+copied.h+', rotation and restore');
  return box;
}
async function runChecks(){
  if(!state.settings.test)return;
  const assert=(ok,label)=>{if(!ok)throw new Error(label)};
  const checkProtection=()=>{
    const flag=$('protection');
    assert(!!flag.offsetWidth===!!(usable()&&state.doc.protected),'incorrect protection indicator');
    if(!flag.offsetWidth)return;
    const style=getComputedStyle(flag);
    assert(flag.querySelector('use')?.getAttribute('href')==='#i-lock'&&flag.querySelector('svg').getBoundingClientRect().width>=14,'missing lock');
    const [r,g,b]=style.color.match(/\d+/g).map(Number);
    assert(+style.fontWeight>=700&&r>g+80&&r>b+80,'incorrect protection style');
    assert($('docInfo').scrollWidth<=$('docInfo').clientWidth+1,'truncated page count');
    assert(flag.scrollWidth<=flag.clientWidth+1&&flag.getBoundingClientRect().right<=$('searchBox').getBoundingClientRect().left,'clipped protection label');
  };
  const shot=async name=>{
    await sleep(230);await paint();
    checkProtection();
    assert($('bar').scrollWidth<=$('bar').clientWidth+2,'toolbar overflow '+name);
    if(state.drawer){
      const d=$(state.mode);
      if(state.mode==='ocr'){
        const area=findButton('ocrArea'),image=area.querySelector('svg');
        assert(image?.querySelector('use')?.getAttribute('href')==='#i-crop'&&image.getBoundingClientRect().width>=16&&
          area.textContent.trim()==='範囲を指定','crop icon hidden '+name);
        for(const b of all('#recognizeActions button'))assert(b.scrollWidth<=b.clientWidth+1,'OCR button clipped '+b.textContent);
      }
      if(state.mode==='print')assert(findButton('printNow').getBoundingClientRect().bottom<=innerHeight,'clipped print button');
      assert(d.scrollWidth<=d.clientWidth+2,'drawer overflow '+name+' '+d.scrollWidth+' / '+d.clientWidth);
    }
    await testStage('capture-'+name);
  };
  try{
    checkProtection();
    if(state.settings.test==='safety-cancel'){
      assert(reviewSteps.length===1&&reviewSteps[0].includes('終了記号')&&!state.doc,'review cancelled');
      assert(await testStage('tab-count')===0,'cancel retained a worker');
      await testStage('done');return;
    }
    if(state.settings.test==='safety-review'){
      assert(reviewSteps.length===2&&reviewSteps[0].includes('終了記号')&&reviewSteps[1].includes('2 / 2'),'expected two-step review');
      assert(safety.input.length===1&&safety.report?.alerts===2,'review findings lost');
      assert(state.doc.sizes.length===2&&!state.doc.dirty,'review modified document');
      await testStage('done');return;
    }
    if(state.settings.test==='safety'){
      if(!background.paused)toggleIndex();
      await waitForUI(()=>safety.pages.has(1),'link overlay',8000);
      const first=safety.pages.get(1);
      assert(first.links.length===3,'expected 3 links');
      assert(first.links[0].level===2&&first.links[0].host==='other.test','host mismatch');
      assert(first.links[1].level===0&&first.links[1].host==='example.test','matching link');
      assert(first.links[2].level===3,'unsupported scheme');
      assert(!first.links[0].url&&!$('linkNotice').hidden&&all('.pdfLink').length===3,'warning and overlays');
      const button=all('.pdfLink')[0];
      actions.locateSafety();
      assert(document.activeElement===button,'locate link');
      button.click();
      await waitForUI(()=>$('dialog').open,'warning dialog');
      assert($('dialogMessage').textContent.includes('other.test')&&!$('dialog').textContent.includes('ブラウザーで開く'),'no direct launch');
      $('dialog').querySelector('.choices button').click();
      await paint();
      const ticket={page:1,index:0,generation:first.generation};
      const {token}=await request('linkAddress',ticket);
      const result=await request('openLink',{...ticket,token,url:'https://ignored.test/'});
      assert(result.testHost==='other.test','host must re-read the PDF');
      await request('openLink',{...ticket,token}).then(()=>assert(false,'ticket replay'),()=>{});
      const pending=await request('linkAddress',ticket);
      await request('linkCancel');
      await request('openLink',{...ticket,token:pending.token}).then(()=>assert(false,'cancelled ticket'),()=>{});
      await request('linkAddress',{...ticket,index:2}).then(()=>assert(false,'blocked target exposed'),()=>{});
      const inspection=detailedSafety(tab);
      cancelTask();
      const partial=await inspection;
      assert(partial.total===2&&partial.pages<2&&!state.doc.dirty,'cancel incomplete inspection');
      const report=await detailedSafety(tab);
      assert(report.pages===2&&report.count===3&&report.alerts===2,'detailed '+JSON.stringify(report));
      await go(2);await waitForUI(()=>safety.pages.has(2),'second page',8000);
      assert(!all('.pdfLink').length&&$('linkNotice').hidden,'old overlays');
      await go(1);assert(all('.pdfLink').length===3&&$('linkNotice').hidden,'cached page');
      await actions.hand();assert(!all('.pdfLink').length,'selection mode');await actions.hand();
      await mutate('pages',{action:'rotate',pages:[1],angle:90},1);
      await waitForUI(()=>safety.pages.has(1),'rotated links');
      assert(safety.pages.get(1).links[0].level===2&&all('.pdfLink').length===3,'rotated warning');
      await mutate('undo',{},1);
      await request('linkAddress',ticket).then(()=>assert(false,'stale ticket'),()=>{});
      await testStage('done');return;
    }
    if(state.settings.test==='clipped-text'){
      await checkClippedText(assert);
      await testStage('done');return;
    }
    if(state.settings.test==='gui-bridge'){
      await checkGUIBridge(assert,shot);
      await testStage('done');return;
    }
    if(state.settings.test==='ocr-save'){
      await checkOCRSave(assert,shot);
      await testStage('done');return;
    }
    if(state.settings.test.startsWith('ocr-check-')){
      await checkOCRRegression(assert,state.settings.test.slice('ocr-check-'.length));
      await testStage('done');return;
    }
    if(state.settings.test==='tabs'){
      await checkDocumentTabs(assert);
      await testStage('done');return;
    }
    if(state.settings.test==='layout-export'){
      await checkLayoutExport(assert,shot);
      await testStage('done');return;
    }
    if(state.settings.test==='export-ocr'){
      await checkExportOcr(assert,shot);
      await testStage('done');return;
    }
    if(state.settings.test==='page-list'){
      await checkPageListPerformance(assert);
      await testStage('done');return;
    }
    if(state.settings.test==='grid-edits'){
      await checkGridEdits(assert,shot);
      await testStage('done');return;
    }
    if(state.settings.test==='grid-readers'){
      await checkGridReaders(assert);
      await testStage('done');return;
    }
    if(state.settings.test==='interaction'){
      await checkInteraction(assert,shot);
      await testStage('done');return;
    }
    if(['performance','startup-time'].includes(state.settings.test)){
      await checkPerformance(assert);
      await testStage('done');return;
    }
    if(['navigation','large-pages','search-catalog'].includes(state.settings.test)){
      await checkNavigation(assert,shot);
      await testStage('done');return;
    }
    if(['print-only','print-dialog'].includes(state.settings.test)){
      await checkPrintJob(assert,shot);
      await testStage('done');return;
    }
    if(state.settings.test==='home'){
      assert(!state.doc,'expected start page');await shot('home');
      const {product,original,copyright,version}=state.settings;
      assert(product&&document.title===product&&$('welcomeTitle').textContent===product&&
        $('edition').textContent===product,'inconsistent product name');
      for(const selector of ['model','exportModel']){
        const choice=$(selector);
        assert(choice.value==='standard'&&choice.options.length===2&&
          choice.options[1].textContent==='伝票用 追加学習版（mixed-v1）','OCR selector '+selector);
      }
      const about=actions.about(),dialog=$('dialog'),body=$('dialogMessage');
      assert($('dialogTitle').textContent===product+'　v'+version&&body.innerText.includes(copyright)&&
        body.innerText.includes('MIT License'),'application identity or license');
      assert((body.querySelector('.derivedFrom')?.innerText||'')===(product===original?'':original+' の派生版'),
        'wrong derivative attribution');
      assert(dialog.open&&body.innerText.includes('Copyright 2014 The PDFium Authors')&&
        body.innerText.includes('BSD 3-Clause License'),'PDFium attribution missing');
      const tech=Array.from(body.querySelectorAll('.aboutTech th'),th=>th.textContent);
      assert(tech.join('|')==='PDFium|PaddleOCR|mixed-v1|Darkline|RTen|WebView2|Rust','technology list');
      assert(body.innerText.includes('Copyright (c) PaddlePaddle Authors.')&&
        body.innerText.includes('mixed-v1')&&body.scrollWidth<=body.clientWidth,'OCR credits or layout');
      const updates=Array.from(dialog.querySelectorAll('.choices button')).filter(b=>b.textContent==='アップデートを確認');
      assert(updates.length===(product===original?1:0),'update button must match the release brand');
      await shot('about');
      actions.theme();await shot('about-dark');actions.theme();
      dialog.querySelector('.choices button:last-child').click();
      await waitForUI(()=>dialog.open&&dialog.classList.contains('licenses'),'notices');
      const tabs=body.querySelectorAll('.licensePanel button'),section=body.querySelector('.licenseText');
      assert(tabs.length===3&&section.textContent.startsWith(original+' 本体')&&
        [copyright,'MIT License','Permission is hereby granted','THE SOFTWARE IS PROVIDED'].every(s=>section.textContent.includes(s)),
        'application license incomplete');
      await shot('licenses');
      section.scrollTop=100;tabs[1].click();
      assert(tabs[1].getAttribute('aria-pressed')==='true'&&!section.scrollTop,'switch to model license');
      const models=section.textContent;
      assert(['PP-OCRv6_small_det_onnx','PP-OCRv6_small_rec_onnx','PP-LCNet_x1_0_doc_ori_onnx',
        'Copyright (c) PaddlePaddle Authors. All rights reserved.','追加学習版（mixed-v1）の変更内容',
        'mixed-v1 is a modified version','INT8','Apache License','TERMS AND CONDITIONS'].every(s=>models.includes(s)),
        'model notices missing');
      await shot('license-models');tabs[2].click();
      const text=section.textContent;
      assert(text.startsWith('PDFium')&&text.includes('Copyright 2014 The PDFium Authors')&&
        text.includes('Redistributions in binary form')&&text.includes('Neither the name of Google Inc.')&&
        text.includes('OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.'),
        'PDFium license incomplete');
      assert(['PDFium / abseil.txt','reader-ocr (Darkline','Copyright (c) 2026 Anomaly','Apache License',
        'Microsoft.Web.WebView2','Rust dependencies','RTen（ONNX 推論エンジン）'].every(s=>text.includes(s)),
        'runtime notices missing');
      await shot('license-dependencies');tabs[0].click();
      assert(section.textContent.includes(copyright)&&!section.textContent.includes('Apache License'),'license scopes');
      dialog.querySelector('.choices button').click();
      await about;await testStage('done');return;
    }
    if(state.settings.test==='save-dialog'){
      if(!background.paused)toggleIndex();
      await changeMode('convert');await chooseFormat('txt');
      $('exportRange').value='1';
      await testStage('dialog cancel');
      assert(!await writeExport()&&!background.done.size,'cancel should precede OCR');
      await testStage('dialog number');
      assert((await writeExport()).output.name===stem()+'_本文 (1).txt','first free number');
      await testStage('dialog convert overwrite');
      assert((await writeExport()).output.name===stem()+'_本文.txt','confirmed conversion overwrite');
      await testStage('dialog revoke');
      const ticket=await request('prepareExport',{format:'txt',suggestion:stem()+'_中止',pages:[1]});
      assert(ticket!=null,'missing export selection');
      await native('cancelExport',{ticket});
      let revoked=false;
      try{await request('export',{ticket,recognized:{1:'revoked'}})}catch(e){revoked=e.message.includes('保存先')}
      assert(revoked,'cancelled export authorization was reused');
      await changeMode('ocr');await actions.ocrHere();
      await testStage('dialog overwrite');
      await actions.ocrFile();
      assert($('toast').textContent.includes(stem()+'_OCR.txt'),'no confirmed overwrite');
      await testStage('dialog folder');
      await actions.ocrFile();
      assert($('toast').textContent.includes(stem()+'_OCR (1).txt'),'stale folder suggestion');
      await testStage('dialog typed');
      await actions.ocrFile();
      assert($('toast').textContent.includes('手入力.txt'),'custom filename lost');
      await testStage('dialog pdf');
      await actions.extract();
      assert($('toast').textContent.toLowerCase().includes(stem().toLowerCase()+'_抽出.pdf'),'no PDF overwrite');
      // Exercise the actual Windows picker with an unsaved original. The
      // driver selects the extracted PDF in this run's temporary folder.
      await changeMode('read');await actions.rotateRight();
      const revision=state.doc.rev,expected=(stem()+'_抽出.pdf').toLowerCase();
      const ctrlO=()=>keyPress(document.body,'o',{ctrlKey:true});
      const button=()=>$('openButton').click();
      assert(state.doc.dirty,'expected unsaved original');
      await testStage('dialog cancel open');
      ctrlO();
      assert(state.cmd,'Ctrl+O did not start open');
      await waitForUI(()=>!state.cmd,'cancel open',25000);
      assert(activeTab===tab&&openTabs.length===1&&state.doc.rev===revision&&!$('dialog').open,'cancel changed original');
      for(const [trigger,label] of [[button,'button'],[ctrlO,'keyboard']]){
        await testStage('dialog open '+label);
        trigger();
        await waitForUI(()=>activeTab!==tab&&document.querySelector('#stage img')?.naturalWidth,'open '+label,25000);
        const copy=activeTab;
        assert(openTabs.length===2&&copy.state.doc.file.toLowerCase()===expected&&!copy.state.doc.dirty,'wrong new PDF');
        await copy.dispatch('closeFile');
        assert(activeTab===tab&&openTabs.length===1&&state.doc.dirty&&state.doc.rev===revision,'original lost after open');
      }
      await actions.undo();
      await testStage('open dialog passed');
      await testStage('done');return;
    }
    if(state.settings.test==='background-all'){
      assert(total()===8&&background,'expected BAL manual');
      $('model').value='mixed-v1';$('model').dispatchEvent(new Event('change'));
      const start=performance.now();
      $('query').value='車いす';
      $('query').focus();
      await search();
      while(background.done.size<total()||background.current){
        if(background.failed.size||performance.now()-start>105000)throw new Error('automatic document scan '+background.error);
        await sleep(80);
      }
      const info=await request('ocrStatus',indexOptions());
      assert(info.pages.length===total()&&info.bytes===background.bytes&&info.bytes>0,'missing full index');
      assert(!state.doc.dirty&&!ocrRows().length&&!ocr.pages.size&&!hasPendingOCR(),'automatic change');
      assert($('indexFoot').dataset.state==='done'&&$('indexToggle').disabled,'completion state');
      assert(state.hits.some(h=>h.page===1&&h.ocr)&&document.activeElement===$('query'),'live search/focus');
      const allHits=state.hits.length;
      const order=state.hits.map(h=>h.page).join();
      actions.closeSearch();
      await search();
      assert(state.hits.length===allHits&&state.hits.map(h=>h.page).join()===order,'different hits after reopening search');
      assert($('results').querySelectorAll('.ocrTag').length===state.hits.filter(h=>h.ocr).length,'OCR tag count');
      await shot('index-done');
      actions.closeSearch();await changeMode('ocr');
      await actions.ocrAll();
      assert(ocr.pages.size===total()&&[...ocr.pages.values()].every(p=>p.cached),'automatic results not reused for all');
      assert(!state.doc.dirty&&ocrRows().length>200,'draft or incomplete results');
      await testStage('background complete '+allHits+' hits, '+info.bytes+' bytes, '+ocrRows().length+' rows');
      await discardOCRClose();await testStage('done');return;
    }
    if(state.settings.test==='background'){
      const waitUntil=async(cond,name,ms=26000)=>{
        const start=performance.now();
        while(!cond()){
          if(performance.now()-start>ms)throw new Error('timeout '+name+' '+background?.error);
          await sleep(50);
        }
      };
      const wide=innerWidth>1100,field=$('query');
      assert(total()===8&&background&&!background.paused&&!$('indexFoot').hidden,'auto OCR off');
      const rev=state.doc.rev;
      field.value='取扱説明書';field.focus();
      await search();
      assert(!state.hits.some(h=>h.page===1),'cover already searchable');
      await waitUntil(()=>background.current===1&&!background.running,'first page');
      const turn=performance.now();
      await go(5);
      await testStage('background render while recognizing ms '+Math.round(performance.now()-turn));
      assert(!state.cmd&&state.page===5&&layer(),'render blocked');
      actions.toggleIndex();
      await waitUntil(()=>background.done.has(1)&&!background.current&&state.hits.some(h=>h.page===1&&h.ocr),'live match');
      await sleep(500);
      assert(background.paused&&background.done.size===1&&!background.current,'did not pause after one page');
      assert(state.page===5&&document.activeElement===field&&!state.hit,'new matches moved reader');
      assert(state.doc.rev===rev&&!state.doc.dirty&&!ocr.pages.size&&!ocr.flat.length,'automatic editable draft');
      assert($('indexFoot').title.includes('キャッシュ')&&background.bytes>0,'memory stats missing');
      const hit=state.hits.findIndex(h=>h.page===1&&h.ocr);
      await showHit(hit);await paint();
      assert(layer().querySelector('.hit')&&state.hit.ocr&&$('results').querySelector('.on .ocrTag'),'highlight or label');
      const highlight=layer().querySelector('.hit').getBoundingClientRect(),popup=$('results').getBoundingClientRect();
      assert(highlight.bottom<=popup.top||highlight.right<=popup.left||highlight.top>=popup.bottom,'search popup covering the match');
      assert($('results').scrollWidth<=$('results').clientWidth+1,'search overflow');
      await shot('index-search');
      actions.closeSearch();
      await changeMode('ocr');
      findButton('ocrArea').click();
      assert(ocr.selecting&&findButton('ocrArea').getAttribute('aria-pressed')==='true','crop button inactive');
      await shot('index-area');
      findButton('ocrArea').click();
      assert(!ocr.selecting&&findButton('ocrArea').getAttribute('aria-pressed')==='false','crop selection remains active');
      await actions.ocrHere();
      const title=ocrRows().find(l=>l.text.includes('取扱説明書'));
      assert(title&&ocr.pages.get(1).cached,'automatic result not reused');
      await recognize([1],title.bbox);
      assert(ocr.pages.get(1).cached&&ocrRows().length<5,'selection not reused');
      await actions.ocrHere();await chooseLine(ocrRows().find(l=>l.text.includes('取扱説明書')));
      const prev=ocr.line.text;
      $('lineEdit').value=prev+' 修正';$('lineEdit').dispatchEvent(new Event('input'));
      $('indexToggle').click();
      await waitUntil(()=>background.current===2&&!background.running,'resume');
      assert(!background.paused,'checkbox did not resume');
      await shot('index-panel');
      await waitUntil(()=>background.done.has(2),'second page');
      assert(ocr.line.text===prev+' 修正'&&$('lineEdit').value===ocr.line.text&&ocr.pages.size===1,'draft changed in background');
      $('lineEdit').value=prev;$('lineEdit').dispatchEvent(new Event('input'));
      await go(6);
      await waitUntil(()=>background.current===6&&!background.running,'visible page');
      actions.toggleIndex();
      await actions.ocrHere();
      await waitUntil(()=>background.automatic.has(6)&&!background.current,'joined automatic job');
      assert(ocr.pages.get(6)?.cached&&background.done.has(6),'running job repeated');
      const doneBefore=new Set(background.done);
      $('model').value='mixed-v1';$('model').dispatchEvent(new Event('change'));
      await waitUntil(()=>!background.checking,'model switch');
      assert(!background.done.size&&background.paused,'wrong model reused');
      $('model').value='standard';$('model').dispatchEvent(new Event('change'));
      await waitUntil(()=>!background.checking,'model return');
      assert([...doneBefore].every(p=>background.done.has(p)),'lost cached standard pages');
      await changeMode('read');await go(8);
      if(!wide)actions.theme();
      actions.toggleIndex();
      await waitUntil(()=>background.current===8&&!background.running,'new current');
      actions.toggleIndex();
      await waitUntil(()=>!background.current,'pause before close');
      const info=await request('ocrStatus',indexOptions());
      assert(info.automatic.length===background.done.size&&info.bytes===background.bytes,'cache metadata');
      await testStage('index pages '+info.pages.length+' bytes '+info.bytes);
      await shot('index-paused');
      actions.toggleIndex();
      await waitUntil(()=>background.current&&!background.running,'active before close');
      await discardOCRClose();
      assert(!state.doc&&!background&&!nativeText.size&&!textBytes&&!searchJob&&!ocr.pages.size&&!$('results').children.length,'cache after close');
      await openDoc();
      await waitUntil(()=>background&&!background.checking,'reopened');
      assert(!background.done.size&&!background.bytes&&!background.paused,'reused old session');
      const before=await request('ocrFind',{page:1,term:'取扱説明書'});
      assert(before===null,'search started OCR');
      await closeDoc();await testStage('done');return;
    }
    if(['protected-ocr','protected-fixture'].includes(state.settings.test)){
      // Only the synthetic three-page fixture is captured. A user's PDF is
      // checked in memory, without screenshots, transcripts or output files.
      const fixture=state.settings.test==='protected-fixture';
      assert(state.doc.protected&&!editable(),'expected protected PDF');
      assert(!pageDetails.size&&!pendingDetails.size&&!detailUnits,'protected document cached editor data');
      if(fixture)assert(total()===3&&state.doc.file==='保護された取説.pdf','unexpected fixture');
      const rev=state.doc.rev;
      const denied=async(op,body)=>{
        try{await request(op,body)}catch{return}
        throw new Error('protected operation accepted: '+op);
      };
      const assertReview=async()=>{
        const rows=ocrRows(),line=ocr.line;
        assert(rows.length&&line&&line.page===state.page,'no review on current page');
        assert(rows.every(r=>r.preview&& !('text' in r)&& !('original' in r)&& !canAddOCR(r)),'readable draft');
        assert(!hasPendingOCR()&&!ocrModified()&&!exportOCRText()&&!linesText(rows),'exportable draft');
        assert(!state.doc.dirty&&state.doc.rev===rev&&!state.doc.undo,'document changed');
        assert($('ocrReviewNotice').getClientRects().length&&
          all('#ocr .ocrWrite').every(b=>!b.getClientRects().length),'writable review controls');
        assert(!$('lineEdit').value&&$('lineEdit').disabled&&$('visible').disabled&&
          ['applyOCR','copyLine','copyPage','ocrFile'].every(id=>findButton(id).disabled),'editable preview');
        assert(!findButton('clearOCR').disabled&&!findButton('ocrHere').disabled,'clear / recognize');
        assert(!all('#ocrTable .item').some(b=>b.title||b.children[1].textContent),'text in row');
        const box=layer().querySelector('.markBox.selected');
        assert(box&&box.title===(line.index+1)+' 行目'&&box.classList.contains(confidence(line)),'selected rectangle');
        const img=$('ocrReviewLine').querySelector('img');
        await img.decode();
        assert(img.naturalWidth>4&&img.complete&&!img.draggable&&!img.alt,'no preview bitmap');
        assert($('ocr').scrollWidth<=$('ocr').clientWidth+2,'preview panel overflow');
      };
      assert(!findButton('ocr').disabled&&['convert','save'].every(id=>findButton(id).disabled),'wrong tool permissions');
      for(const mode of ['text','image','pages'])assert(findButton(mode).disabled===!allowMode(mode),'wrong '+mode+' permission');
      assert(findButton('print').disabled===!state.doc.printDpi,'print permission changed');
      await denied('ocr',{page:1});
      await denied('searchText',{page:1,scan:1});
      await denied('searchRun',{page:1});
      assert(!background&&$('indexPanel').hidden&&$('indexFoot').hidden,'automatic OCR for protected file');
      for(const op of ['ocrStatus','ocrFind','ocrPrime','ocrPlan','cancelOcrSave'])await denied(op,{page:1,term:'a'});
      if(!state.doc.extract)await denied('content',{page:1});
      await denied('overlay',{lines:[]});
      await denied('objectBoxes',{page:1,detail:false});
      if(!state.doc.rights.content)await denied('imageBoxes',{page:1});
      for(const op of ['objectBoxes','figureBoxes','areaCopy'])
        await denied(op,{page:1,bbox:[0,0,15,15]});
      await changeMode('ocr');
      assert(state.mode==='ocr'&&state.drawer,'protected OCR drawer');
      await testStage('review-start '+total()+' pages');
      $('model').value='standard';
      await actions.ocrHere();
      if(!fixture&&!ocr.line&&total()>1){await go(2);await actions.ocrHere()}
      await assertReview();
      await testStage('review-standard '+state.page+' page '+ocrRows().length+' rows');
      if(ocrRows().length>1){
        await actions.lineDown();await assertReview();
        await actions.lineUp();
      }
      const ctrlC=new KeyboardEvent('keydown',{key:'c',ctrlKey:true,bubbles:true,cancelable:true});
      assert(!$('ocrTable').dispatchEvent(ctrlC),'OCR copy shortcut was not blocked');
      await actions.applyOCR();await actions.ocrFile();await actions.copyPage();await actions.copyLine();
      await changeMode('read');await changeMode('ocr');await assertReview();
      if(fixture){
        await shot('review');
        actions.theme();await shot('review-dark');actions.theme();
        const first=ocr.line.bbox;
        await recognize([1],first);await assertReview();
        assert(ocr.pages.get(1).region&&ocrRows().length<5,'unfiltered preview');
        await rotatePreview(false);
        assert(visibleAngle(1)===90&&!state.doc.dirty,'manual preview rotation');
        await rotatePreview(true);await assertReview();
        assert(state.auto,'automatic rotation lock');
      }
      await actions.clearOCR();
      assert(!ocrRows().length&&!ocr.pages.size&&!layer().querySelector('.markBox')&&
        !$('ocr').querySelector('.reviewBitmap')&&!state.doc.dirty,'clear review');
      $('model').value='mixed-v1';
      if(fixture){
        await actions.ocrAll();
        assert(ocr.pages.size===3&&ocr.pages.get(1).lines.length&&!ocr.pages.get(2).lines.length&&ocr.pages.get(3).lines.length,'scan, blank and text pages');
        await changeMode('read');await go(2);await changeMode('ocr');
        assert(!ocr.line&&$('ocrReviewLine').hidden&&!findButton('ocrHere').disabled&&
          all('#ocrTable .item').every(b=>b.classList.contains('otherPage')),'stale preview on blank page');
        await changeMode('read');await go(3);await changeMode('ocr');
      }else{
        await go(Math.min(3,total()));
        await actions.ocrHere();
      }
      await assertReview();
      await testStage('review-mixed '+state.page+' page '+ocrRows().length+' rows');
      if(state.doc.printOnly){
        await changeMode('print');
        assert(printPlan&&!$('printOnlyBar').hidden&&$('paper').childElementCount,'no protected preview');
        assert(!all('#printer option').some(o=>/pdf|xps|onenote/i.test(o.value)),'file printer available');
        await testStage('preview '+total()+' pages '+state.doc.printDpi+' dpi '+$('printAccess').textContent);
        await actions.discardJob();
        assert(!ocrRows().length&&!printPlan&&!state.doc.undo&&!state.doc.dirty,'preview cancel did not reset session');
      }
      await closeDoc();checkProtection();
      assert(!state.doc&&!ocrRows().length&&!$('ocr').querySelector('img'),'review after close');
      await testStage('done');return;
    }
    if(state.settings.test==='text-catalog'){
      assert(total()===141,'wrong catalog');
      await go(8);await changeMode('text');
      const marks=()=>all('.textMark',layer());
      const selected=()=>layer().querySelector('.textMark.selected');
      const row=i=>$('textList').querySelector('.item[data-index="'+i+'"]');
      const byIndex=i=>layer().querySelector('.textMark[data-number="'+(i+1)+'"]');
      const bounds=node=>node.getBoundingClientRect();
      const middle=node=>{
        const r=bounds(node),clientX=r.left+r.width/2,clientY=r.top+r.height/2;
        return {target:document.elementFromPoint(clientX,clientY),clientX,clientY};
      };
      const checkSelection=()=>{
        const mark=selected(),rect=bounds(mark),tag=mark.querySelector('.textNumber');
        assert(getComputedStyle(mark).borderWidth==='0px'&&getComputedStyle(mark,'::before').borderStyle==='solid','text stroke inside PDF box');
        assert(mark.querySelectorAll('.handle').length===4,'missing text handles');
        for(const handle of mark.querySelectorAll('.handle')){
          const h=bounds(handle);
          assert((h.x+h.width/2<rect.left||h.x+h.width/2>rect.right)&&
                 (h.y+h.height/2<rect.top||h.y+h.height/2>rect.bottom),'handle over glyphs');
        }
        assert(tag&&tag.textContent===mark.dataset.number&&getComputedStyle(tag).pointerEvents==='none','selection number');
        const n=bounds(tag);
        assert(n.width>n.height&&!marks().some(m=>{
          const r=bounds(m);
          return r.left<n.right&&r.right>n.left&&r.top<n.bottom&&r.bottom>n.top;
        }),'number covers text or rotates with page');
      };
      const first=edit.item,original=first.bbox.slice();
      assert(edit.items.length===387&&marks().length===387&&first.text.includes('グレーチング'),'page 8 text boxes');
      assert(all('.item',$('textList')).length<80,'dense text list mounted offscreen rows');
      assert(marks().every(m=>getComputedStyle(m,'::before').borderStyle==='solid'),'missing inactive stroke');
      const page=bounds(layer()),scale=state.zoom*96/72;
      assert(marks().every(m=>{
        const b=edit.items[Number(m.dataset.number)-1].bbox,r=bounds(m);
        return Math.abs(r.left-page.left-b[0]*scale)<.5&&Math.abs(r.top-page.top-b[1]*scale)<.5;
      }),'text bounds moved');
      checkSelection();
      await testStage('text boxes '+marks().length+' scale '+state.zoom+' first '+original);
      for(let i=0;i<70&&!$('thumbs').querySelector('.current img')?.complete;i++)await sleep(50);
      await shot('text-fit');
      const entry=row(4),letter=byIndex(4),other=row(9),otherMark=byIndex(9);
      entry.dispatchEvent(new PointerEvent('pointerenter'));
      assert(letter.classList.contains('preview')&&edit.item===first,'list hover selected or missed text');
      entry.dispatchEvent(new PointerEvent('pointerleave'));
      letter.dispatchEvent(new PointerEvent('pointerenter'));
      assert(!letter.classList.contains('preview')&&entry.classList.contains('preview'),'text hover missed list');
      letter.dispatchEvent(new PointerEvent('pointerleave'));
      assert(!entry.classList.contains('preview')&&middle(letter).target===letter,'letter not clickable');
      letter.click();await paint();
      assert(edit.item===edit.items[4]&&$('objectText').value==='書'&&!editModified(),'single glyph selection');
      checkSelection();await shot('text-letter');
      assert(row(9)===other&&byIndex(9)===otherMark,'unrelated row rebuilt on selection');
      keyPress(row(4),'ArrowDown');await paint();
      assert(edit.item===edit.items[5]&&document.activeElement===row(5),'text list keyboard');
      const field=$('objectText'),saved=field.value;
      field.value=saved+'修正';field.dispatchEvent(new Event('input'));
      assert(row(9)===other&&byIndex(9)===otherMark&&editModified(),'unrelated row rebuilt on input');
      const cancel=selectObj(first);await paint();
      assert($('dialog').open,'unsaved text not protected');
      $('dialog').querySelector('button').click();await cancel;
      assert(edit.item===edit.items[5]&&field.value===saved+'修正','cancel lost pending text');
      field.value=saved;field.dispatchEvent(new Event('input'));
      assert(!editModified(),'reverted input stayed dirty');
      await selectObj(first);
      for(const corner of [0,1,2,3]){
        const handle=selected().querySelector('[data-corner="'+corner+'"]');
        const hit=middle(handle),action=editGesture(hit);
        assert(hit.target===handle&&action?.mode==='resize'&&action.corner===corner,'unreachable handle '+corner);
        const u=corner===0||corner===3?-4:4,v=corner<2?-5:5;
        dragEdit(action,[action.start[0]+u,action.start[1]+v]);
        const expected=original.slice();expected[u<0?0:2]+=u;expected[v<0?1:3]+=v;
        assert(edit.box.every((n,i)=>Math.abs(n-expected[i])<.001),'text resize jumped');
        actions.clearBox();
      }
      assert(!editModified()&&edit.box.join()===original.join()&&editGesture(middle(selected()))?.mode==='move','failed restore or move hit area');
      await actions.turn();checkSelection();
      state.angles.delete(8);await fit('page');await zoom(1.42);
      assert(edit.item===first&&edit.box.join()===original.join(),'selection changed after zoom');
      await fit('page');await go(6);
      const visible=edit.items.filter(o=>textOnPage(o.bbox,points()));
      assert(visible.length>0&&visible.length<edit.items.length&&edit.item===visible[0]&&marks().length===visible.length,'outside text clutter');
      const list=$('textList'),originalScroll=list.scrollTop;
      const firstVisible=row(edit.items.indexOf(visible[0]));
      assert(Math.abs(bounds(firstVisible).top-bounds($('textList')).top)<3,'list started at off-page text');
      list.scrollTop=0;await paint();await paint();
      assert(row(0)?.lastChild.textContent==='表示外','off-page entry missing');
      list.scrollTop=originalScroll;await paint();await paint();
      await shot('text-dense');
      await go(137);actions.theme();await shot('text-table');actions.theme();
      await changeMode('read');
      assert(!marks().length&&!state.doc.dirty&&!editModified(),'text inspection changed PDF');
      $('includeOCR').checked=false;
      await closeDoc();await testStage('done');return;
    }
    if(state.settings.test==='artwork-catalog'){
      assert(total()===141,'wrong catalog');
      if(state.rail)await actions.thumbs();
      await go(6);await changeMode('image');
      const marks=()=>all('.picMark',layer());
      const log=async msg=>testStage('artwork '+msg);
      const badges=async(...counts)=>{
        await pictures.badges;
        const tabs=all('#pictureModes button');
        assert(tabs.length===3,'three mode buttons');
        tabs.forEach((tab,i)=>{
          const n=counts[i],badge=tab.querySelector('.modeBadge');
          assert(badge?.textContent===(n>=100?'99+':String(n)),'badge '+tab.textContent+' expected '+n);
          assert(tab.title.endsWith(n.toLocaleString('ja-JP')+' 件')&&tab.title===tab.getAttribute('aria-label'),'missing exact count');
          const r=tab.getBoundingClientRect(),b=badge.getBoundingClientRect();
          const label=document.createRange();label.selectNodeContents(tab.firstChild);
          assert(label.getBoundingClientRect().left>=r.left&&b.right<=r.right,'badge overflow '+tab.textContent);
        });
      };
      const original=edit.images;
      assert(pictures.mode==='image'&&edit.items.length===16&&marks().length===16,'16 original shadows');
      assert(findButton('drawFigure').hidden,'draw button in image mutation mode');
      await badges(16,9,1930);
      assert(!pictures.cache.has('object'),'badge loaded inspector geometry');
      await log('badges '+all('#pictureModes button').map(b=>b.title).join(' / '));
      await shot('shadows');
      state.widths.other=288;layout();await render();actions.theme();
      await badges(16,9,1930);await shot('badges-dark');
      pictureBadge('image',99);pictureBadge('figure',100);
      await badges(99,100,1930);
      pictureBadge('image',100);await badges(100,100,1930);
      pictureBadge('image',16);pictureBadge('figure',9);
      actions.theme();delete state.widths.other;layout();await render();
      await actions.pickFigures();
      const candidates=edit.images;
      const hits=edit.items.filter(({bbox:[l,t,r,b]})=>l<483&&r>272&&t<387&&b>247);
      assert(hits.length===1,'central drawing split or overlapping');
      const chair=hits[0];
      await selectObj(chair);
      const [l,t,r,b]=chair.bbox;
      await log('figures '+edit.items.length+' chair '+chair.bbox.join(','));
      await badges(16,edit.items.length,1930);
      assert(l>215&&l<=247&&t>212&&t<=232&&r>=505&&r<530&&b>=406&&b<418,'chair cropped or joined to heading');
      assert(marks().length===edit.items.length&&layer().querySelectorAll('.selected .handle').length===4,'figure selection');
      assert($('imageActions').hidden&&findButton('addImage').hidden&&$('imageForm').querySelector('[data-act=applyObj]').hidden,'figure mutations enabled');
      assert(!findButton('copyObj').disabled&&!findButton('ocrImageArea').disabled,'figure copy or OCR disabled');
      assert($('imageGeometry').getBoundingClientRect().bottom<=innerHeight+1,'figure fields not visible');
      await shot('chair');
      dragEdit({mode:'resize',start:[l,t],box:chair.bbox.slice(),corner:0},[l+2,t+4]);
      assert(!editModified()&&pickedRegion()[0]===l+2&&chair.bbox[0]===l,'figure adjustment edited document');
      await actions.pickImages();await actions.pickFigures();
      assert(edit.item===chair&&pickedRegion()[0]===l+2,'figure adjustment lost on mode change');
      actions.clearBox();assert(pickedRegion()[0]===l,'reset automatic selection');
      actions.drawFigure();dragEdit({mode:'new',start:[30,50]},[80,90]);
      assert(pickedRegion().join(',')==='30,50,80,90'&&!findButton('copyObj').disabled,'manual selection');
      await selectObj(chair);await actions.applyObj();
      assert(!state.doc.dirty&&edit.item===chair,'editing figure changed PDF');
      await actions.pickObjects();
      const objects=edit.images;
      await log('objects '+objects.all.length+' visible '+objects.visible.length);
      assert(objectMode()&&objects.all.length>3000&&edit.visibleOnly&&edit.items.length>1800,'recursive object count');
      await badges(16,9,objects.visible.length);
      assert(layer().querySelector('canvas.objectMap')&&marks().length===1,'unbounded overlay');
      assert(all('.item',$('imageList')).length<100,'unbounded object list');
      assert(!findButton('drawFigure').hidden&&!findButton('drawFigure').disabled,'missing object region button');
      assert($('imageActions').hidden&&$('imageGeometry').querySelector('input').readOnly,'object edit affordance');
      const canvas=layer().querySelector('.objectMap'),paper=canvas.getBoundingClientRect(),[w,h]=points();
      const click=async()=>{
        canvas.dispatchEvent(new MouseEvent('click',{bubbles:true,detail:1,clientX:paper.left+paper.width*372/w,clientY:paper.top+paper.height*340/h}));
        await sleep(60);
      };
      await click();const last=edit.item;
      await click();assert(edit.item!==last,'object cycle failed');
      assert(layer().querySelector('.objectMap')===canvas,'object overlay rebuilt on selection');
      assert($('imageList').querySelector('.selected'),'object selection outside virtual list');
      await shot('all-objects');
      const manualBox=await checkObjectRegion(assert,shot);
      changeObjectFilter('image');
      assert(edit.items.length===16&&edit.items.every(o=>o.kind==='image'&&o.depth>0),'nested image filter');
      await actions.originalBounds();
      assert(edit.items.length===31,'missing off-page images');
      await badges(16,9,objects.all.length);
      await selectObj(edit.items.find(o=>!o.visible));
      assert(findButton('copyObj').disabled&&findButton('ocrImageArea').disabled,'hidden object copy');
      await actions.visibleBounds();changeObjectFilter('path');
      assert(edit.items.length>1000,'paths missing');
      await selectObj(edit.items.at(-1));
      assert($('imageList').querySelector('.selected')&&$('imageList').scrollTop>0,'cannot reach final path');
      await shot('paths');
      changeObjectFilter('text');assert(edit.items.length>800,'text missing');
      changeObjectFilter('form');assert(edit.items.length>=16,'forms missing');
      changeObjectFilter('all');
      await actions.pickImages();assert(edit.images===original&&edit.items.length===16,'image mode not restored');
      await actions.pickFigures();assert(edit.images===candidates&&edit.item===chair,'figure selection not restored');
      await actions.turn();assert(edit.item===chair&&visibleAngle(6)===90,'rotation lost figure');
      await zoom(1.15);assert(edit.item===chair,'zoom lost figure');
      state.angles.delete(6);await fit('page');
      await go(4);
      assert(figureMode()&&!edit.items.includes(chair)&&!pictures.cache.has('object')&&!pictures.overlay,'stale bounds');
      await badges(14,12,291);
      await log('spread figures '+edit.items.length);await shot('spread-figures');
      await actions.pickObjects();changeObjectFilter('image');
      assert(edit.items.length===12,'missing spread images');
      actions.drawFigure();
      dragEdit({mode:'new',start:[10,20]},[50,60]);
      layer().dispatchEvent(new PointerEvent('pointerdown',{bubbles:true,button:0,clientX:30,clientY:40}));
      assert(dragging?.kind==='edit','missing pending drag');
      await go(137);await badges(0,0,477);
      assert(!dragging,'drag leaked to next page');
      assert(!manualRegion()&&!pickedRegion()&&!edit.items.length,'region leaked to next page');
      assert(!findButton('drawFigure').disabled,'region disabled with zero matching objects');
      actions.drawFigure();dragEdit({mode:'new',start:[15,25]},[65,85]);
      assert(pickedRegion()?.join()==='15,25,65,85'&&!findButton('copyObj').disabled&&!$('imageAreaOCR').hidden,'empty filter region');
      await log('empty image filter and page switch');
      actions.drawFigure();changeObjectFilter('all');await actions.pickFigures();
      await shot('badges-zero');
      // A rapid switch should not repaint the old page when delayed replies arrive.
      await go(22);
      const stale=actions.pickObjects();
      await paint();await actions.pickImages();await stale;
      assert(pictures.mode==='image'&&edit.images===pictures.cache.get('image')&&!pictures.overlay,'stale response');
      await badges(32,9,7172);
      await actions.pickObjects();
      assert(edit.items.length>1000&&all('.item',$('imageList')).length<100,'large page list not bounded');
      await actions.pickFigures();
      await go(6);await selectObj(edit.items.find(o=>o.bbox.join()===chair.bbox.join()));
      $('model').value='mixed-v1';$('model').dispatchEvent(new Event('change'));
      await actions.ocrImageArea();
      const result=ocr.pages.get(6);
      assert(result?.model==='mixed-v1'&&result.region.join()===chair.bbox.join(),'OCR did not receive selected region');
      await log('mixed-v1 region '+result.region.join(','));
      await changeMode('image');assert(figureMode(),'lost mode after OCR');
      await selectObj(edit.items.find(o=>o.bbox.join()===chair.bbox.join()));
      await actions.ocrImageArea();
      assert(ocr.pages.get(6)?.cached,'OCR cache miss');
      await changeMode('image');await actions.pickObjects();
      actions.drawFigure();
      dragEdit({mode:'new',start:manualBox.slice(0,2)},manualBox.slice(2));
      await actions.ocrImageArea();
      const manualResult=ocr.pages.get(6);
      assert(state.mode==='ocr'&&manualResult?.model==='mixed-v1'&&manualResult.region?.join()===manualBox.join(),'wrong object region OCR');
      await log('object area OCR '+manualResult.region.join(','));
      assert(!state.doc.dirty,'inspection changed PDF');
      $('includeOCR').checked=false;
      await closeDoc();assert(!pictures.cache.size&&!pictures.overlay&&!edit.loading&&!edit.images&&!ocr.pages.size,'cache after close');
      assert(!pictures.badges&&!pictures.requests.size&&all('.modeBadge').every(b=>b.textContent==='…'),'counts retained after close');
      await testStage('done');return;
    }
    if(/^image-(?:boxes|catalog)-\d+$/.test(state.settings.test)){
      const n=Number(state.settings.test.split('-').at(-1));
      const catalog=state.settings.test.startsWith('image-catalog-');
      if(state.rail)await actions.thumbs();
      await go(n);await changeMode('image');
      const marks=()=>all('.picMark',layer());
      const selected=()=>layer().querySelector('.picMark.selected');
      const rows=()=>all('.item',$('imageList'));
      const check=()=>{
        assert(edit.items.length===marks().length&&marks().length===rows().length,'missing boxes or rows');
        assert(new Set(edit.items.map(o=>o.id)).size===edit.items.length,'duplicate image id');
        assert(marks().every(m=>m.querySelector('.pictureNumber')?.textContent===m.dataset.number),'missing number');
        assert(edit.item&&rows()[Number(selected().dataset.number)-1].classList.contains('selected'),'selection mismatch');
      };
      await testStage('boxes '+n+' all '+edit.images.all.length+' visible '+edit.images.visible.length+' grouped '+edit.items.filter(row=>row.grouped).length);
      check();await shot('image-panel');
      if(innerHeight>=685)assert($('imageGeometry').getBoundingClientRect().bottom<=innerHeight+1,'image geometry clipped');
      await actions.drawer();check();await shot('image-boxes');
      if(catalog){
        assert(total()===141&&n===4,'catalog fixture');
        assert(edit.items.length===14&&edit.images.visible.length===12,'unexpected catalog image count');
        assert(edit.item.grouped&&edit.item.visible&&edit.item.bbox[1]<0,'first placement');
        assert(findButton('deleteImage').disabled&&!findButton('copyObj').disabled&&!findButton('ocrImageArea').disabled,'unsafe grouped controls');
        const previous=edit.item;
        const hidden=edit.items.find(row=>!row.visible);
        await selectObj(hidden);
        assert(findButton('copyObj').disabled&&findButton('ocrImageArea').disabled,'hidden pixels available');
        await selectObj(previous);
        await actions.visibleBounds();check();
        assert(edit.items.length===12&&edit.item.id===previous.id,'scope changed selection');
        assert(findButton('pickImages').querySelector('.modeBadge').textContent==='12','visible image badge');
        assert(edit.items.every(row=>row.bbox.every((x,i)=>x===row.visible[i])),'wrong visible position');
        const qr=edit.items.at(-1);
        const small=marks().find(m=>m.dataset.number==='12');
        small.click();await sleep(60);check();
        assert(edit.item===qr&&qr.bbox[0]>1080&&qr.bbox[2]<1134,'QR not selectable');
        await shot('image-visible');
        const current=edit.images;
        await zoom(1.3);check();
        assert(edit.images===current&&edit.item===qr,'zoom lost position');
        await fit('page');await actions.turn();check();
        assert(edit.images===current&&edit.item===qr,'rotation lost position');
        await shot('image-turn');
        await actions.originalBounds();check();
        assert(edit.item.id===qr.id&&selected().dataset.number==='14','original index');
        assert(findButton('pickImages').querySelector('.modeBadge').textContent==='14','all image badge');
        await go(5);assert(edit.images!==current&&!edit.items.includes(qr),'old page retained');
        await go(n);check();
        assert(edit.items.length===14,'page return');
        state.angles.delete(n);await fit('page');
        const paper=layer().getBoundingClientRect(),[w,h]=points();
        const clientX=paper.left+paper.width*408/w,clientY=paper.top+paper.height*145/h;
        const clickHere=async()=>{
          const node=document.elementFromPoint(clientX,clientY);
          assert(node.closest('.picMark'),'missed overlapping pictures');
          node.dispatchEvent(new MouseEvent('click',{bubbles:true,clientX,clientY,detail:1}));
          await sleep(35);check();
        };
        await clickHere();
        assert(selected().dataset.number==='4','selected the cropped margin of the other portrait');
        await clickHere();
        assert(selected().dataset.number==='3','could not cycle through overlapping photos');
        const region=edit.item.visible;
        $('model').value='mixed-v1';$('model').dispatchEvent(new Event('change'));
        await actions.ocrImageArea();
        const first=ocr.pages.get(n);
        assert(first?.model==='mixed-v1'&&first.region.every((v,i)=>v===region[i]),'OCR used unclipped photo');
        await changeMode('image');await selectObj(edit.items[3]);
        await actions.ocrImageArea();
        assert(ocr.pages.get(n)?.cached&&ocr.pages.get(n).region[0]!==region[0],'OCR of sibling was not reused');
        await testStage('image-regions-mixed-v1-reused');
      }
      await changeMode('read');
      assert(!edit.images&&!edit.item&&!edit.loading&&!layer().querySelector('.picMark'),'edit state leaked');
      assert(!state.doc.dirty,'selecting a picture changed PDF');
      $('includeOCR').checked=false;
      await closeDoc();await testStage('done');return;
    }
    if(['mixed-tech','mixed-figure'].includes(state.settings.test)){
      const tech=state.settings.test==='mixed-tech';
      const target=tech?'TECHNOS':'注意',mode=tech?'image':'text';
      assert(usable()&&total()>=4,'missing mixed input');
      await go(4);await changeMode(mode);
      const old=await request('content',{page:4,detail:false});
      assert(old.text.trim().length>20&&!old.text.includes(target),'expected missing text in an image');
      const quick=$(tech?'imageOCR':'quickOCR');
      assert(quick.offsetHeight&&!quick.disabled,'missing OCR shortcut');
      $('model').value=tech?'mixed-v1':'standard';$('model').dispatchEvent(new Event('change'));
      await shot('shortcut');
      quick.click();
      for(let i=0;i<400&&(!ocr.pages.has(4)||state.cmd);i++)await sleep(50);
      assert(state.mode==='ocr'&&ocr.pages.get(4)?.model===model(),'page with native text was skipped');
      const added=ocrRows().filter(canAddOCR);
      const existing=ocrRows().filter(l=>l.existing);
      await testStage('mixed-count existing '+existing.length+' new '+added.length+' '+added.map(l=>l.text.slice(0,12)).join(' / ').slice(0,180));
      assert(ocrRows().every(l=>!l.unchecked)&&existing.length>0,'native text missing');
      assert(existing.every(l=>l.pdfPaint==='visible')&&added.every(l=>!l.pdfPaint),'wrong painted text in mixed PDF');
      assert(layer().querySelectorAll('.ocrMark.pdfText').length===existing.length&&$('ocrInfo').querySelector('.pdfTextKey'),'missing blue PDF text key');
      const mark=recognitionMarks.get(layer()).get(existing[0]).box;
      const blue=getComputedStyle(mark,'::before');
      assert(blue.borderTopStyle==='solid'&&blue.borderTopColor.includes('8, 118, 227'),'PDF text frame must match text editing');
      assert(added.some(l=>l.text.includes(target)),'image text missing');
      assert(added.length===(tech?2:1)&&added.every(l=>l.text.trim()===target),'unexpected extra OCR near existing type');
      assert(exportOCRText().includes(target)&&!findButton('applyOCR').disabled,'cannot use new text');
      assert(ocr.line===added[0],'start editing at first image text');
      if(tech){
        $('lineEdit').dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',bubbles:true}));
        await sleep(60);
        assert(ocr.line===added[1],'proofreading should skip native text');
      }
      await chooseLine(existing[0]);
      assert($('lineEdit').disabled&&$('visible').disabled,'must not overwrite an existing text layer');
      assert(mark.classList.contains('selected')&&ocr.rows.get(existing[0])?.classList.contains('pdfText')&&$('lineHint').textContent.includes('青枠'),'blue frame selection');
      await testStage('paint visible '+existing.length+' new '+added.length);
      await shot('pdf-text');
      await chooseLine(added.find(l=>l.text.includes(target)));
      assert(!$('lineEdit').disabled,'OCR of the image must be correctable');
      await shot('mixed');
      const ocrSearch=searchOCRScope(4);
      assert(ocrSearch.manual&&background.done.has(4)===background.automatic.has(4),'manual recognition changed automatic progress');
      const beforeApply=await request('ocrFind',{page:4,ocrSearch,term:tech?'ＴＥＣＨ ｎｏｓ':target});
      assert(beforeApply.length===added.length&&beforeApply.every(h=>h.ocr&&h.boxes.length&&h.display.includes(target)),'mixed native/scan matches before apply');
      await clearOCR();toast('');
      assert(ocrRows().length===0&&!$('lineEdit').value,'failed to clear list');
      const [x,y,r,b]=added[0].bbox;
      actions.ocrArea();
      const rect=layer().getBoundingClientRect(),[pw,ph]=points();
      const gesture=(type,u,v)=>new PointerEvent(type,{bubbles:true,button:0,clientX:rect.x+rect.width*u/pw,clientY:rect.y+rect.height*v/ph});
      layer().dispatchEvent(gesture('pointerdown',r,b));
      layer().dispatchEvent(gesture('pointerup',x,y));
      for(let k=0;k<60&&(state.cmd||!ocr.pages.get(4)?.region);k++)await sleep(50);
      assert(!ocr.selecting&&layer().querySelector('.ocrScope'),'missing region highlight');
      assert(ocr.pages.get(4)?.cached&&ocr.pages.get(4).region&&ocrRows().length===1&&ocr.line.text.trim()===target,'region result');
      assert($('ocrInfo').textContent.includes('再利用'),'missing reuse feedback');
      await shot('region');
      await recognize([4],[0,0,4,4]);toast('');
      assert(ocr.pages.get(4)?.cached&&!ocrRows().length&&findButton('applyOCR').disabled,'stale lines after an empty selection');
      await actions.ocrHere();
      assert(ocr.pages.get(4).cached&&ocrRows().length===added.length+existing.length,'full result lost after region');
      if(tech){
        await changeMode('image');
        assert(edit.item&&!$('imageAreaOCR').hidden,'missing selection shortcut');
        await actions.ocrImageArea();
        assert(ocr.pages.get(4)?.cached&&ocr.pages.get(4).region&&ocrRows().length===1&&ocr.line.text.trim()===target,'selection did not use page result');
        assert((await exportOCRRows(4,'standard')).rows.length===1,'export widened the selected image');
        await actions.ocrHere(); // The file assertions below cover both images on the page.
        assert(ocrRows().filter(canAddOCR).length===added.length,'whole-page draft not restored');
      }
      await changeMode('convert');chooseFormat('txt');$('exportRange').value='4';
      assert(!$('withImages').checked&&$('imageMode').value==='figures'&&$('imageModeOption').hidden,'image option default');
      assert(!$('withOCR').checked&&exportOptions().withOCR&&!$('simpleExport').open,'TXT OCR preset');
      const plain=await writeExport();
      assert(plain.output.name.endsWith('.txt')&&!plain.report.images,'TXT output must be plain');
      assert($('toast').textContent.includes('再利用'),'export failed to reuse OCR');
      await chooseFormat('txt',true);
      assert(!exportOptions().withOCR,'TXT preset leaked into simple TXT');
      $('withOCR').checked=true;$('withOCR').dispatchEvent(new Event('change'));
      $('withImages').checked=true;$('withImages').dispatchEvent(new Event('change'));
      assert(!$('dpiOption').hidden&&!$('imageModeOption').hidden&&findButton('writeExport').textContent.includes('ZIP'),'missing export settings');
      await chooseFormat('docx');toast('');await shot('pictures');
      assert(all('.artBox',layer()).length===(tech?2:3),'wrong preview count');
      if(!tech)assert(artwork.boxes[1][0]<artwork.boxes[2][0],'photo order reversed');
      layer().querySelector('.artBox').click();
      assert(layer().querySelector('.artBox').getAttribute('aria-pressed')==='false','exclude figure');
      assert(layer().querySelector('.artBox[aria-pressed=true]').dataset.number==='1','visible numbering must match export');
      await chooseFormat('txt',true);
      assert((await writeExport()).report.images===(tech?1:2),'omitted image was exported');
      layer().querySelector('.artBox').click();
      assert(!artwork.omit.size,'could not restore exclusion');
      for(const fmt of ['docx','xlsx','md']){
        chooseFormat(fmt);
        const out=await writeExport();
        assert(out.report.images===(tech?2:3),'wrong image count '+fmt+' '+out.report.images);
        assert($('toast').textContent.includes('再利用'),'repeat conversion repeated OCR');
      }
      chooseFormat('html',true);$('imageMode').value='pages';$('imageMode').dispatchEvent(new Event('change'));
      assert(!layer().querySelector('.artBox'),'figure preview in full-page mode');
      const html=await writeExport();toast('');
      assert(html.report.images===1,'whole page image missing');
      await chooseFormat('html');
      const fixed=await writeExport();
      assert(fixed.report.ocrLines===0&&fixed.report.textLines>0,'simple OCR leaked to HTML');
      await chooseFormat('pptx',true);
      const saved=await writeExport();
      assert(saved.report.ocrLines===added.length&&saved.report.textLines>0,'incorrect positioned OCR');
      assert($('toast').textContent.includes('再利用'),'positioned export repeated OCR');
      await testStage('TXT and faithful PPTX reused '+added.length+' OCR lines, main HTML excluded OCR');
      chooseFormat('png');
      assert($('imagesOption').hidden&&$('imageModeOption').hidden&&$('ocrOption').hidden&&!$('dpiOption').hidden,'duplicate export options');
      assert(!state.doc.dirty&&ocrRows().length>0,'export must keep the document and OCR draft intact');
      await changeMode('ocr');
      await actions.ocrHere();
      await testStage('cache exported and reused '+ocrRows().length+' rows, region, DOCX, XLSX, MD, HTML');
      await applyOCR();toast('');
      assert(ocr.applied,'no commit');
      const updated=await request('content',{page:4,detail:false});
      assert(updated.text.includes(target),'image text was not searchable');
      await testStage('save-test');
      await changeMode('read');$('query').value=target;await search();
      assert(state.hits.some(h=>h.page===4),'new text missing from search');
      actions.closeSearch();await go(4);await changeMode('ocr');
      await actions.ocrHere();
      assert(!ocr.applied&&ocrRows().length>0,'manual re-read was skipped');
      assert(ocr.pages.get(4).cached,'OCR repeated after invisible text');
      const extra=ocrRows().filter(canAddOCR);
      assert(extra.length===0&&findButton('applyOCR').disabled,'would add duplicate rows '+extra.map(l=>l.text).join(',').slice(0,160));
      await shot('recheck');
      await testStage('done');return;
    }
    assert(usable()&&total()===8,'BAL document not loaded');
    if(state.settings.test==='mixed-all'){
      // Retain the original image and pre-fill only the title on page 4.
      await mutate('overlay',{lines:[{page:4,bbox:[44.63,26.23,133.12,49.08],text:'使いかた'}]},4);
      assert((await request('content',{page:4,detail:false})).text.trim()==='使いかた','mixed fixture');
      await changeMode('ocr');
      $('model').value='mixed-v1';$('model').dispatchEvent(new Event('change'));
      await actions.ocrAll();
      const rows=ocr.pages.get(4)?.lines||[];
      assert(ocr.pages.size===8&&state.page===4,'all-page mixed recognition');
      assert(rows.some(l=>l.existing&&l.text.includes('使いかた'))&&rows.filter(canAddOCR).length>10,'missed chapter or scan');
      assert(canAddOCR(ocr.line),'focus the first new result');
      await shot('mixed-all');
      await applyOCR();
      assert(ocr.applied,'failed to apply all-page OCR');
      const saved=(await request('content',{page:4,detail:false})).text;
      assert(saved.length>200&&saved.split('使いかた').length===2,'duplicated existing chapter heading');
      await testStage('save-test');
      await actions.ocrHere();
      assert(ocrRows().length>10&&ocrRows().every(l=>l.existing),'duplicate mixed text after rescanning');
      await testStage('done');return;
    }
    const before=$('stage').querySelector('img').src;
    assert(before.startsWith('data:image/png;base64,')&&before.length>4000,'no preview');
    await testStage('first-page');
    await sleep(850);await shot('read');
    if(state.settings.test==='quick'){await testStage('done');return}
    if(state.settings.test==='virtual'){
      await changeMode('print');
      assert(printPlan.faces.length===4,'booklet plan');
      await shot('print');
      await testStage('virtual-test');await testStage('done');return;
    }
    if(state.settings.test==='all-ocr'){
      await changeMode('ocr');
      $('model').value='mixed-v1';$('model').dispatchEvent(new Event('change'));
      await actions.ocrAll();
      assert(ocr.pages.size===8&&ocrRows().length>50,'empty OCR '+ocr.pages.size+'/'+ocrRows().length);
      await testStage('recognized-'+ocrRows().length+'-lines');
      await chooseLine(ocrRows().at(-1));assert(state.page===8,'cross-page selection');
      await shot('review');
      await applyOCR();assert(ocr.applied,'commit all pages');
      await testStage('save-test');
      for(const page of allPages()){
        const d=await request('content',{page,detail:false});
        assert(d.text.trim().length>0,'missing text layer '+page);
      }
      await testStage('done');return;
    }
    await actions.book();
    assert(opening()[0]===0&&opening()[1]===1,'front cover');
    await go(2);assert(opening().join(',')==='2,3','spread');await shot('spread');
    await actions.book();await go(1);
    await changeMode('ocr');
    assert(model()==='standard','default OCR');
    $('model').value='mixed-v1';$('model').dispatchEvent(new Event('change'));
    await actions.ocrHere();
    const l=ocrRows().find(l=>l.text.includes('取扱説明書'));
    assert(l&&ocr.pages.get(1).model==='mixed-v1','mixed OCR failed');
    await chooseLine(l);
    assert(layer().querySelector('.markBox.selected')&&$('lineEdit').value===l.text,'OCR selection');
    await shot('ocr');
    const original=l.text;
    keyPress($('lineEdit'),'Enter',{isComposing:true});await paint();
    assert(ocr.line===l,'IME commit changed OCR row');
    const delta=l.order+1<ocrRows().length?1:-1;
    keyPress($('ocrTable'),delta>0?'ArrowDown':'ArrowUp',{shiftKey:true});await paint();
    assert(ocr.selected.size===2&&ocr.line===ocr.flat[l.order+delta],'OCR range selection');
    await chooseLine(l);
    $('lineEdit').value='取扱説明書 改訂';$('lineEdit').dispatchEvent(new Event('input'));
    assert(ocrModified()&&exportOCRText().includes('改訂'),'edit OCR');
    await actions.ocrHere();
    assert(ocr.pages.get(1).cached&&ocrModified()&&exportOCRText().includes('改訂'),'repeat OCR lost correction');
    await chooseLine(l);
    await toggleDrawer();await toggleDrawer();
    assert($('lineEdit').value.includes('改訂'),'lost correction');
    $('lineEdit').value=original;$('lineEdit').dispatchEvent(new Event('input'));
    const priorEpoch=state.epoch,commit=applyOCR();
    await waitForUI(()=>state.epoch!==priorEpoch,'OCR mutation');
    assert(ocr.applied&&findButton('applyOCR').disabled,'OCR remained editable while refreshing');
    await commit;toast('');
    assert(state.doc.dirty&&state.doc.undo&&ocr.applied,'apply failed');
    await changeMode('read');$('query').value='取扱説明書';await search();
    assert(state.hits.length>0&&layer().querySelector('.hit'),'could not search Japanese');
    await shot('search');actions.closeSearch();
    await changeMode('text');
    $('invisible').checked=true;$('invisible').dispatchEvent(new Event('change'));await sleep(80);
    assert(edit.items.length>0,'no OCR objects');
    await shot('text');
    await actions.undo();assert(!state.doc.dirty&&state.doc.redo,'undo');
    await actions.redo();assert(state.doc.dirty,'redo');await actions.undo();
    await changeMode('image');await shot('image');
    await changeMode('pages');await sleep(400);await shot('pages');
    await setPages([1,2]);await actions.rotateRight();
    assert(size(1).w>size(1).h&&size(2).w>size(2).h,'rotation');await actions.undo();
    await changeMode('convert');await shot('convert');
    $('withOCR').checked=true;$('withImages').checked=true;await chooseFormat('xlsx');
    assert(layer().querySelectorAll('.artBox').length===8,'cover should contain eight drawings without title');
    await shot('pictures');
    await changeMode('print');assert(printPlan&&printPlan.faces[0].join(',')==='8,1','booklet first face');
    await shot('print');await actions.rightBind();assert(printPlan.faces[0].join(',')==='1,8','right binding');
    $('printMode').value='single';await replan();assert(printPlan.paper.h===297,'booklet orientation leaked to single');
    await changeMode('read');await go(1);await actions.theme();await shot('dark');
    assert(!state.doc.dirty,'must finish without changing source');
    await changeMode('ocr');await actions.ocrHere();
    assert(ocr.pages.get(1)?.cached,'hot page expected after undo');
    const token='session-check-'+Date.now()+'-'+Math.random().toString(36).slice(2);
    $('lineEdit').value=token;$('lineEdit').dispatchEvent(new Event('input'));
    assert(ocr.line.text===token,'session check input');
    await testStage('probe-'+token);
    $('lineEdit').value=ocr.line.original;$('lineEdit').dispatchEvent(new Event('input'));
    await discardOCRClose();
    assert(!state.doc&&!ocr.pages.size&&!ocr.rows.size&&!ocr.flat.length&&!ocr.selected.size&&!ocr.line&&!$('lineEdit').value&&!$('ocrTable').children.length,'OCR retained on close');
    assert(!artwork.omit.size&&!artwork.boxes.length&&!$('results').children.length&&!$('textList').children.length,'document state retained on close');
    await openDoc();await changeMode('ocr');
    assert(!ocr.flat.length&&!$('lineEdit').value,'draft returned after re-open');
    await actions.ocrHere();
    assert(ocr.pages.get(1)?.cached===false&&exportOCRText().includes('取扱説明書'),'old OCR session reused after re-open');
    await testStage('closed-and-reopened-without-cache');
    await discardOCRClose();
    await testStage('done');
  }catch(e){await testStage('fail:'+String(e)+' '+String(e.stack).slice(0,300))}
}
