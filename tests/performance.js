// For ui-test only. Exercise the real WebView, IPC, worker and browser PNG decoder.
// No screenshots, document text or image data are written to the report.
// Compare only complete rows, including the page numbers. Count a thumbnail
// when its pixels are available, not when its empty button has been mounted.
async function checkPageListPerformance(assert){
  assert(total()>=100&&editable(),'use the catalog or a long navigation fixture');
  if(!background.paused)toggleIndex();
  const grid=$('grid'),rail=$('thumbs');
  const visible=root=>{
    const rect=root.getBoundingClientRect();
    return all('.thumb',root).filter(node=>{
      const box=node.getBoundingClientRect();
      return box.top>=rect.top-1&&box.bottom<=rect.bottom+1;
    });
  };
  const loaded=t=>{const img=t.querySelector('img');return img?.complete&&img.naturalWidth>0};
  const settle=async()=>{
    await paint();await paint();
    await waitForUI(()=>!reads.size&&!thumbBusy&&!thumbQueue.size,'thumbnail queue',45000);
  };
  const measure=async(name,root,act,expected)=>{
    await testStage('perf-start');
    const start=performance.now();
    await act();
    await paint();
    let sample=visible(root);
    if(!sample.some(t=>+t.dataset.page===expected)){
      await waitForUI(()=>visible(root).some(t=>+t.dataset.page===expected),'show '+expected);
      sample=visible(root);
    }
    // At 920×620 the previous grid showed four complete pages.
    const four=sample.slice(0,4),first=sample.slice(0,12);
    await waitForUI(()=>four.every(loaded),name+' first four',45000);
    const fourMs=Math.round(performance.now()-start);
    await waitForUI(()=>first.every(loaded),name+' first thumbnails',45000);
    const firstMs=Math.round(performance.now()-start);
    await waitForUI(()=>sample.every(loaded),name+' remaining thumbnails',45000);
    const ms=Math.round(performance.now()-start);
    await testStage('perf '+JSON.stringify({name,ms,fourMs,firstMs,visible:sample.length,nodes:all('.thumb',root).length}));
    await settle();
  };
  await settle();
  await measure('grid-open',grid,()=>changeMode('pages'),1);
  await testStage('capture-page-list');
  await measure('grid-end',grid,()=>{grid.scrollTop=grid.scrollHeight},total());
  await measure('grid-back',grid,()=>{grid.scrollTop=0},1);
  await measure('rail-end',rail,()=>{rail.scrollTop=rail.scrollHeight},total());
  await measure('rail-back',rail,()=>{rail.scrollTop=0},1);
  assert(state.page===1&&state.pages.size===1&&!state.doc.dirty,'scrolling changed the document');
  await closeDoc();
}

async function checkPerformance(assert){
  assert(editable()&&total()>=8,'expected an editable PDF of at least 8 pages');
  if(!background.paused)toggleIndex();
  const first=layer(1)?.parentElement.querySelector('img');
  assert(first?.dataset.raster,'missing first page');
  await first.decode();
  assert(first.naturalWidth>0,'empty first page');
  // On the same host as Start-Process. Caption updates precede the raster.
  await testStage('perf '+JSON.stringify({name:'open-first',decodedAt:Date.now()}));
  if(state.settings.test==='startup-time')return;
  const settle=async()=>{
    const start=performance.now();
    await paint();await paint();
    while(reads.size||thumbBusy||thumbQueue.size||background.checking){
      assert(performance.now()-start<30000,'render queue stalled');
      await sleep(20);
    }
  };
  const measure=async(name,work)=>{
    await testStage('perf-start');
    const start=performance.now(),info=await work();
    const ms=Math.round((performance.now()-start)*10)/10;
    await testStage('perf '+JSON.stringify({name,ms,...info}));
  };
  const checkPage=n=>{
    const img=layer()?.parentElement.querySelector('img');
    assert(state.page===n&&img?.complete&&img.naturalWidth,'missing page '+n);
  };
  await settle();
  if(total()>500){
    await measure('grid',async()=>{
      await changeMode('pages');
      void $('grid').scrollHeight;
      return {nodes:all('.thumb').length};
    });
    await measure('jump-grid',async()=>{
      for(const n of [total(),15,302,1,500,total()-1]){
        await go(n);
        const t=$('grid').querySelector('.current');
        assert(Number(t?.dataset.page)===n,'wrong grid page');
        void t.offsetTop;
      }
      return {nodes:all('.thumb').length};
    });
    const sample=await request('content',{page:1,detail:false});
    const fixture=sample.text.trim().match(/^(.*Test Page )1$/);
    if(fixture){
      await measure('search-numbered',async()=>{
        $('query').value=fixture[1]+total();
        await search();
        assert(!searchJob.error&&state.hits.length===1&&state.hit?.page===total(),'missing final page');
        checkPage(total());
      });
    }
  }else{
    if(state.rail)await actions.thumbs();
    await settle();
    for(const [edge,color] of [[320,true],[1280,true],[2240,true],[1280,false]]){
      await measure('render-'+edge+(color?'':'-gray'),async()=>{
        let chars=0;
        for(const page of [1,4,6,8]){
          const url=await request('render',{page,edge,color});
          chars+=url.length;
          const img=new Image();img.src=url;await img.decode();
          assert(Math.max(img.naturalWidth,img.naturalHeight)===edge,'unexpected resolution');
        }
        return {chars};
      });
    }
    await measure('turn-7',async()=>{
      await Promise.all([2,3,4,5,6,7,8].map(n=>go(n)));
      checkPage(8);
    });
    await measure('zoom-6',async()=>{
      await Promise.all(Array.from({length:6},()=>zoom(1.13)));
      checkPage(8);
    });
    await fit('page');
    if(total()===141){
      await changeMode('text');
      const items=edit.items.filter(o=>textOnPage(o.bbox,points())).slice(0,10);
      assert(items.length===10,'text sample missing');
      await measure('select-10',async()=>{
        for(const item of items){
          await selectObj(item);
          assert(edit.item===item,'selection drift');
          void layer().offsetWidth;
        }
      });
      await changeMode('read');
      for(const term of ['pdf-no-match-01982','pdf-no-match-01234']){
        $('query').value=term;
        await measure(nativeText.size?'search-again':'search',async()=>{
          await search();
          assert(!state.hits.length&&!searchJob.error,'unexpected search result');
        });
      }
      await go(1);await settle();
      await measure('search-hits',async()=>{
        $('query').value='グレーチング';await search();
        assert(state.hits.some(h=>h.page===8)&&layer()?.querySelector('.hit')&&!searchJob.error,'missing search highlight');
        return {nodes:state.hits.length};
      });
    }
    resetSearch();
    await go(4);await fit('page');await settle();
    const view=$('viewport'),rect=view.getBoundingClientRect();
    // Use actual wheel events over 8 frames, rather than six synchronous
    // calls to zoom(). Include the final full-resolution decode in the time.
    await measure('wheel-8',async()=>{
      for(let i=0;i<8;i++){
        view.dispatchEvent(new WheelEvent('wheel',{deltaY:-100,bubbles:true,cancelable:true,
          clientX:rect.left+rect.width*.46,clientY:rect.top+rect.height*.52}));
        await paint();
      }
      const s=paperSizes()[0],edge=Math.max(s.px,s.py)*Math.max(1.5,devicePixelRatio);
      const wanted=rasterKey(4,edge,true).tag;
      await waitForUI(()=>{
        const img=layer(4)?.parentElement.querySelector('img');
        return img?.dataset.raster===wanted&&img.complete&&img.naturalWidth;
      },'final wheel image',15000);
    });
    await fit('page');await settle();
    if(total()===141){
      await measure('tools-6',async()=>{
        for(let round=0;round<2;round++){
          await changeMode('text');assert(state.content?.objects?.length,'text tools');
          await changeMode('image');assert(edit.images?.all?.length,'picture tools');
          await changeMode('read');checkPage(4);
        }
      });
      await changeMode('text');
      await go(8);await go(4);
      await measure('edit-revisit',async()=>{
        for(const page of [8,4,8,4]){
          await go(page);checkPage(page);
          assert(state.content?.objects?.length&&edit.item,'edit selection missing');
        }
      });
      // Also test keys on separate frames, with previously unseen pages.
      await changeMode('read');await go(15);await settle();
      await measure('page-down-7',async()=>{
        for(let i=0;i<7;i++){
          keyPress($('viewport'),'PageDown');
          await paint();
        }
        await waitForUI(()=>{
          const img=layer(22)?.parentElement.querySelector('img');
          return state.page===22&&img?.dataset.raster&&img.complete&&img.naturalWidth&&!reads.size;
        },'PageDown final image');
        checkPage(22);
      });
    }
  }
  assert(!state.doc.dirty,'benchmark must not edit PDF');
  await closeDoc();
}
