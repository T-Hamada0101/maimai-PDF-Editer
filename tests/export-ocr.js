// Real WebView2 + PDFium. Count new jobs separately from polls and cache hits.
async function checkExportOcr(assert,shot){
  assert(total()===141&&background&&!background.paused,'expected catalog with automatic indexing');
  const send=native,starts=[],reads=[],ranges=[],results=[],figures=[];
  const change=(id,value)=>{
    $(id)[typeof value==='boolean'?'checked':'value']=value;
    $(id).dispatchEvent(new Event('change'));
  };
  const until=async(cond,label)=>{
    const start=performance.now();
    while(!cond()){
      if(performance.now()-start>30000)throw new Error(label+' '+background?.error);
      await sleep(50);
    }
  };
  native=(op,body={},files)=>{
    if(op==='ocrPrime'&&!body.poll)starts.push(body.page);
    if(op==='prepareExport')ranges.push(body.pages.join(','));
    if(op==='export')results.push(Object.keys(body.recognized).join(','));
    if(op==='figureBoxes')figures.push(body.page);
    if(op!=='ocr')return send(op,body,files);
    assert($('busyText').textContent.includes('1 / 1（原稿 5 ページ）'),'OCR progress includes unrelated pages');
    return send(op,body,files).then(info=>{
      reads.push({page:body.page,model:body.model,cached:info.cached});
      return info;
    });
  };
  try{
    await go(5);await changeMode('convert');await chooseFormat('html',true);await actions.exportCurrent();
    const index=background,base=model();
    starts.length=0;
    assert(!$('withOCR').checked&&!$('withImages').checked,'unexpected export defaults');
    const first=await writeExport();
    change('withOCR',true);change('withOCR',false);
    change('withImages',true);change('imageMode','pages');change('imageMode','figures');
    change('withImages',false);change('withImages',true);
    // Cross both the input debounce and the initial automatic OCR delay.
    await sleep(4500);
    const second=await writeExport();
    toast('');await shot('page-five');
    await testStage('HTML off '+JSON.stringify({starts,reads,ranges,results,figures,completed:[...index.done]}));
    assert(first.report.images===0&&second.report.images===6,'wrong HTML image count');
    assert(ranges.join('|')==='5|5'&&results.join('|')==='|'&&!reads.length,'unexpected export OCR');
    assert(figures.join(',')==='5','redundant figure preview');
    const foot=$('indexFoot'),bar=foot.parentElement;
    assert(foot.dataset.state==='waiting'&&foot.textContent.includes('検索用OCR')&&
      $('indexAction').textContent==='待機中'&&bar.scrollWidth<=bar.clientWidth+1,'ambiguous OCR status');
    change('withOCR',true);change('exportModel','mixed-v1');
    change('withOCR',false);
    await sleep(1200);
    await testStage('model switch '+JSON.stringify({sameIndex:index===background,base,model:model(),starts}));
    assert(index===background&&model()===base,'export model reset the search index');
    assert(!starts.length,'conversion started background jobs');
    change('withOCR',true);
    await writeExport();
    change('withImages',false);await writeExport();
    await testStage('HTML on '+JSON.stringify({starts,reads,ranges,results}));
    assert(reads.length===2&&reads.every(r=>r.page===5&&r.model==='mixed-v1')&&
      !reads[0].cached&&reads[1].cached,'repeat export did not reuse page 5');
    assert(results.join('|')==='||5|5'&&ranges.every(p=>p==='5')&&!starts.length,'OCR escaped the range');
    assert(!background.done.has(5)&&!state.doc.dirty,'different model polluted the index or changed the PDF');
    await changeMode('read');
    await until(()=>background.current&&!background.running,'automatic OCR did not resume');
    const inFlight=background.current;
    await changeMode('convert');
    await until(()=>!background.current,'in-flight OCR was not collected');
    await sleep(1000);
    assert(background===index&&background.done.has(inFlight)&&starts.length===1,'index continued during conversion');
    assert($('exportModel').value==='mixed-v1','lost export model');
    assert($('exportRange').value==='5'&&foot.title.includes('1 / 141'),'lost range or cache');
    await changeMode('read');toggleIndex();
    await changeMode('convert');
    assert($('indexAction').textContent==='停止中','manual pause shown as temporary wait');
    await changeMode('read');await sleep(1000);
    assert(index.paused&&starts.length===1,'manual pause lost on leaving conversion');
    await testStage('index resumed and drained '+inFlight+', manual pause preserved');
  }finally{native=send}
}
