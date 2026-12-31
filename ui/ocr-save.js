// The tab owns the draft and native session. The active tab owns the modal
// even when the user closes a different tab or quits with multiple PDFs.
const excludedAuto=new Set();
const reviewHistory=new Map();

function losesCorrections(op,body){
  if(!ocrModified())return false;
  const affected=new Set(op==='image'?[body.page]:op==='overlay'?body.lines.map(l=>l.page):
    ['delete','split','rotate','crop'].includes(body.action)?body.pages:[]);
  return ocr.flat.some(l=>affected.has(l.page)&&changed(l));
}

// Each edit stores the worker's new-to-old page map and only the drafts
// detached by that edit. Unchanged pages carry the *latest* selection in
// either direction, including a clear (null) made after moving the page.
function carryReview(op,meta,committing=false,body={}){
  const back=op==='undo',key=back?state.doc.rev:meta.rev;
  const current=new Map();
  for(const page of excludedAuto)current.set(page,null);
  if(!ocr.applied)for(const [page,r] of ocr.pages)current.set(page,r);
  let link=reviewHistory.get(key);
  if(!back&&op!=='redo'){
    const origins=meta.ocrOrigins||allPages();
    // A successfully applied layer consumes its drafts, even though its
    // invisible text need not invalidate the worker's pixel cache.
    if(committing)for(const page of ocr.pages.keys())origins[page-1]=null;
    // Split halves have no reusable geometry in ocrOrigins. Keep the
    // source page numbers separately so only the opt-out crosses a split.
    const split=op==='pages'&&body.action==='split'?[...new Set(body.pages)].sort((a,b)=>a-b):[];
    link={origins,split,sameSize:origins.length===total(),detached:new Map()};
    reviewHistory.set(key,link);
  }
  const next=link.detached;
  if(!back)link.split.forEach((source,offset)=>{
    if(!current.has(source))return;
    // Each earlier split added one page. On redo, prefer any explicit
    // selection made on the individual half before undoing the split.
    const first=source+offset;
    for(const child of [first,first+1])if(!next.has(child))next.set(child,null);
  });
  link.origins.forEach((old,i)=>{
    if(!old){
      // A rotated/cropped or otherwise changed page has no reusable boxes.
      // Keep the opt-out rather than silently widening a limited selection.
      if(link.sameSize&&current.has(i+1)&&!next.has(i+1))next.set(i+1,null);
      return;
    }
    const from=back?i+1:old,to=back?old:i+1;
    if(current.has(from)){next.set(to,current.get(from));current.delete(from)}
  });
  // Explicit Apply updates its on-screen geometry in place.
  link.detached=committing&&op==='overlay'?structuredClone(current):current;
  const keep=new Set([meta.rev,...meta.ocrHistory]);
  for(const rev of reviewHistory.keys())if(!keep.has(rev))reviewHistory.delete(rev);
  const restore=[];
  excludedAuto.clear();
  for(const [page,r] of next){
    excludedAuto.add(page);
    if(!r)continue;
    r.page=page;r.opts={...r.opts,page};
    for(const l of r.lines)l.page=page;
    restore.push(r);
  }
  return restore;
}

function layerDrafts(withAutomatic){
  const drafts=new Map();
  if(!ocr.applied)for(const r of ocr.pages.values()){
    const edits={};
    for(const l of r.lines){
      if(canAddOCR(l)&&changed(l))edits[l.index]={text:l.text,visible:l.visible};
    }
    drafts.set(r.page,{...r.opts,edits});
  }
  if(withAutomatic&&background)for(const page of background.automatic){
    if(!background.saved.has(page)&&!excludedAuto.has(page)&&!drafts.has(page))
      drafts.set(page,recognitionOptions(page,model()));
  }
  return [...drafts.values()].sort((a,b)=>a.page-b.page);
}

async function setAskAutoOCR(enabled){
  await native('askAutoOCR',{enabled});
  state.settings.askAutoOCR=enabled;
}
actions.askAutoOCR=async()=>{
  await setAskAutoOCR(!state.settings.askAutoOCR);
  toast(state.settings.askAutoOCR?'自動OCRだけでも閉じるときに保存を確認します。':'自動OCRだけのときは保存を確認せず閉じます。');
};

async function saveDocument(closing,owner){
  const doc=state.doc;
  if(!doc||doc.protected)return closing;
  const include=$('includeOCR').checked;
  const manual=hasPendingOCR();
  const onlyAuto=!doc.dirty&&!manual&&!editModified();
  if(closing&&onlyAuto&&(!include||!state.settings.askAutoOCR))return true;
  const visible=!ocr.applied&&ocr.flat.some(l=>canAddOCR(l)&&l.visible&&l.text.trim());
  // Replacing the active revision must not discard unrelated pending input.
  const unfinished=editModified()||visible||(!include&&ocrModified());
  if(unfinished){
    const reason=editModified()?'入力中の編集':visible?'紙面にも表示する訂正':'保存対象から外した OCR の訂正';
    const choice=await owner.promptUser('反映前の変更があります',doc.file+'\n\n'+reason+'があります。保存するにはキャンセルして、先に変更を反映してください。',
      ['キャンセル',closing?'保存せず閉じる':'反映前の変更を除いて保存']);
    if(!choice||closing)return !!choice;
  }
  let plan,received=false;
  try{
    if(include&&!unfinished){
      try{
        if(background?.checking)await owner.busy('認識結果を確認しています…',()=>background.initial);
        if(background?.current||background?.running){
          await owner.busy('認識結果を確認しています…',()=>refreshIndex(background));
          paintIndex();
        }
        const drafts=layerDrafts(true);
        if(drafts.length)plan=await owner.busy('既存文字の位置を確認しています…',()=>request('ocrPlan',{drafts}));
      }catch(e){
        const answer=await owner.promptUser('透明文字を準備できませんでした',doc.file+'\n\n'+e.message+'\n未反映の OCR 結果は保存されません。',
          closing?['キャンセル','保存せず閉じる','追加せず保存']:['キャンセル','追加せず保存']);
        if(!answer)return false;
        if(closing&&answer===1)return true;
        // Keep the normal save path usable even if a layer exceeds its limit.
        plan={failed:true};
      }
    }
    const rows=plan?.lines||0;
    const skipped=plan?.skipped||[];
    const uncertain=plan?.uncertain||[];
    if(closing&&!rows&&!unsaved()&&!plan?.failed)return true;
    let useLayer=!!(rows||plan?.complete);
    let mute;
    if(!plan?.failed&&(closing||rows||skipped.length||uncertain.length||plan?.noHint)){
      const panel=el('div','saveSummary');
      panel.append(el('div','saveFile',doc.file));
      if(rows){
        panel.append(el('div','saveCount',plan.pages+' ページに透明文字を '+rows.toLocaleString('ja-JP')+' 行追加'));
        if(doc.dirty)panel.append(el('div','','反映済みの編集も一緒に保存します。'));
        panel.append(el('div','','既存の文字と重なる箇所は除き、紙面の見た目と向きは維持します。'));
        if(plan.complete)panel.append(el('div','',plan.complete+' ページは次回から自動OCRを省略します。'));
        if(background&&(background.current||background.done.size<total()))
          panel.append(el('div','','認識が終わった範囲だけを保存します。'));
      }else if(closing){
        panel.append(el('div','','未保存の変更があります。'));
      }
      if(skipped.length)panel.append(el('div','','既存文字を確認できないページは追加対象外です。\n'+pageSpec(skipped)+' ページ'));
      if(uncertain.length)panel.append(el('div','','既存文字との境界を特定できない部分は追加せず、そのページの完了記録は付けません。\n'+pageSpec(uncertain)+' ページ'));
      if(plan?.noHint)panel.append(el('div','','PDF の末尾を確認できないため、OCR の完了記録を付けずに保存します。次回も自動認識します。'));
      if(closing&&onlyAuto){
        mute=el('input');mute.type='checkbox';
        const label=el('label');label.append(mute,'今後、自動OCRだけのときは確認せず閉じる');
        panel.append(label);
      }
      const choices=closing?['キャンセル','保存せず閉じる','別名で保存']:
        rows?['キャンセル','追加せず保存','追加して保存']:['キャンセル','保存に進む'];
      const choice=await owner.promptUser(rows?'検索用の文字を保存しますか？':closing?'変更を保存しますか？':plan?.noHint?'完了記録を付けずに保存しますか？':'追加できないページがあります',panel,choices);
      if(!choice)return false;
      if(closing&&choice===1){
        if(mute?.checked)await setAskAutoOCR(false);
        return true;
      }
      if(!closing&&rows&&choice===1)useLayer=false;
    }
    const r=await owner.busy('PDF を保存しています…',()=>request('save',{
      suggestion:stem()+(useLayer&&rows?'_検索用':'_編集'),
      ocrTicket:useLayer?plan.ticket:undefined
    }));
    if(!r)return false;
    received=true;
    if(r.meta.rev!==doc.rev){
      carryReview('save',r.meta,true);
      resetOCR();
      loadMeta(r.meta,state.page,false,false,{op:'overlay'});
      // Quitting may be cancelled at another document's confirmation.
      if(active()&&usable()&&(!closing||openTabs.length>1)){
        layout();refreshTools();
        if(state.mode==='print')await replan();else await render();
      }
    }else state.doc=r.meta;
    updateTabLabel(tab);
    if(active()){
      title();await native('caption',{file:r.meta.file});
      toast('保存しました　'+r.output.name+'　'+readable(r.output.bytes)+(useLayer&&rows?'　透明文字 '+rows+' 行':''));
    }
    if(mute?.checked)await setAskAutoOCR(false);
    return true;
  }finally{
    if(plan?.ticket&&!received)await native('cancelOcrSave',{ticket:plan.ticket}).catch(()=>{});
  }
}
