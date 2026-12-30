// Exercise actual WebView2 controls, native save tickets and the OCR queue.
async function checkLayoutExport(assert,shot){
  const change=(id,value)=>{
    $(id)[typeof value==='boolean'?'checked':'value']=value;
    $(id).dispatchEvent(new Event('change'));
  };
  assert(total()===141,'layout catalog');
  await go(5);await changeMode('convert');await setExportRange('5-6');
  const menu=$('simpleExport'),summary=menu.querySelector('summary');
  const send=native,jobs=[],pending=[],ocr=[];
  native=(op,body={},files)=>{
    if((op==='ocrPrime'&&!body.poll)||op==='ocr')jobs.push([op,body.page,body.model]);
    if(op==='prepareExport')pending.push(body);
    if(op==='export')ocr.push(Object.keys(body.recognized));
    return send(op,body,files);
  };
  const pick=async (key,simple=false)=>{
    if(simple&&!menu.open){summary.click();await paint()}
    const root=simple?'simpleFormats':'formats';
    const button=$(root).querySelector('[data-format="'+key+'"]');
    assert(button.offsetWidth>0,'missing format '+key);
    button.click();await paint();
    assert(button.classList.contains('on')&&format===key&&simpleOutput===simple,'selection '+key);
    assert(all('#convert button[data-format].on').length===1&&menu.open===simple,'selection conflict');
    assert($('exportRange').value==='5-6','lost page range');
    if(!simple){
      assert(!previewFigures()&&!layer()?.querySelector('.artBox'),'simple preview leaked to preset');
      assert(!all('#convert select,#convert input[type=checkbox]').some(b=>b.offsetWidth),'preset exposes settings');
    }
  };
  const capture=async name=>{
    toast('');await shot(name);
    for(const b of all('#convert button[data-format]'))if(b.offsetWidth)assert(b.scrollWidth<=b.clientWidth+1,'clipped '+b.textContent);
    const save=findButton('writeExport').getBoundingClientRect(),panel=$('convert');
    assert(save.bottom<=innerHeight+1&&save.width>100,'save button clipped');
    await testStage(name+' panel '+panel.clientWidth+' x '+panel.clientHeight+' scroll '+panel.scrollHeight);
    if(panel.clientHeight>=537&&panel.clientWidth>=330){
      assert(panel.scrollHeight<=panel.clientHeight+1,'overflow at '+name);
      assert(findButton('exportAll').getBoundingClientRect().bottom<=save.top,'page shortcuts behind footer');
    }
  };
  // Check both sides of the responsive breakpoints with the longest form open.
  const checkDrawerSizes=()=>{
    const style=$('drawer').style,panel=$('convert'),original=style.cssText,issues=[];
    try{
      for(const width of [288,316,317,344]){
        style.width=width+'px';
        for(const height of [537,610,611,685,730,731,805,950,951]){
          style.height=height+'px';
          const extra=panel.scrollHeight-panel.clientHeight;
          if(extra>1||panel.scrollWidth>panel.clientWidth+1)issues.push(width+'x'+height+' overflow '+extra);
          for(const b of all('#convert button[data-format]'))if(b.scrollWidth>b.clientWidth+1)issues.push(width+'x'+height+' '+b.textContent);
        }
      }
    }finally{style.cssText=original}
    assert(!issues.length,'drawer '+issues.slice(0,6).join(', '));
  };
  try{
    assert(!menu.open&&!simpleOutput&&format==='html'&&$('formats').firstElementChild.classList.contains('on'),'initial HTML');
    assert(all('#formats button').map(b=>b.dataset.format).join(',')==='html,pptx,txt','preset order');
    assert(!$('htmlLayout')&&!$('pptxLayout')&&all('#convert select,#convert input[type=checkbox]').every(b=>menu.contains(b)),'settings outside disclosure');
    assert(!menu.querySelector('input:checked'),'unexpected initial simple output');
    await capture('main-html');
    await pick('docx',true);
    change('withOCR',true);change('withImages',true);change('exportDpi','300 dpi');
    change('exportModel',model()==='standard'?'mixed-v1':'standard');
    await refreshArtwork();
    assert(previewFigures()&&layer().querySelector('.artBox'),'missing simple artwork');
    layer().querySelector('.artBox').click();
    await capture('simple-options');
    checkDrawerSizes();
    summary.click();await paint();
    assert(!menu.open&&simpleOutput&&$('simpleSummary').textContent.includes('DOCX'),'collapsed selection lost');
    for(const key of ['html','pptx']){
      await pick(key);
      if(key==='pptx')await capture('main-pptx');
      const {report}=await writeExport();
      assert(report.layout&&report.textLines>250&&report.ocrLines===0&&report.images===14&&report.separate>=180,'wrong preset '+key);
      await testStage(key+' '+JSON.stringify(report));
    }
    assert(pending.every(x=>x.layout==='preserve'&&x.dpi===150&&!x.images&&!x.omitFigures),'simple settings leaked to layout');
    assert(!jobs.length&&ocr.every(a=>!a.length),'unexpected preset OCR '+JSON.stringify(jobs));
    await pick('txt');
    assert(exportOptions().withOCR&&exportOptions().exportModel===model()&&!exportOptions().images,'TXT preset');
    await capture('main-txt');
    const txt=await writeExport();
    assert(txt.output.name.endsWith('.txt')&&!txt.report.images,'TXT became ZIP');
    assert(ocr.at(-1).join(',')==='5,6'&&jobs.map(j=>j[1]).join(',')==='5,6'&&jobs.every(([op,,m])=>op==='ocr'&&m===model()),'TXT OCR escaped range');
    await testStage('TXT OCR '+JSON.stringify(jobs));
    await pick('html',true);
    assert($('withImages').checked&&$('withOCR').checked&&exportOptions().dpi===300&&artwork.omit.get(5)?.has(0),'simple settings lost');
    change('withImages',false);change('withOCR',false);change('exportDpi','150 dpi');
    await pick('pptx',true);await capture('simple-faithful');
    const out=await writeExport();
    assert(out.report.layout&&out.report.images===0&&out.report.separate===0&&out.report.ocrLines===0,'faithful');
    assert(pending.at(-1).layout==='faithful'&&pending.every(x=>x.pages.join(',')==='5,6'),'page or layout changed');
    await pick('txt',true);
    assert(!exportOptions().withOCR,'main OCR leaked to simple TXT');
    await pick('txt');
    assert(exportOptions().withOCR,'unchecked simple OCR suppressed TXT');
    assert(!state.doc.dirty,'export changed input');
  }finally{native=send}
}
