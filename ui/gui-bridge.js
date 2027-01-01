// A grant belongs to one native tab. Never follow the current tab implicitly.
function forgetBridge(){
  if(guiShare?.tab!==tab)return;
  clearTimeout(guiShare.timer);
  guiShare=null;
  tab.node?.classList.remove('sharing');
  const stop=header.querySelector('#stopAI');
  stop.hidden=true;stop.title='';
  if(activeTab?.state.doc)revealTab();
}

actions.stopAI=async()=>{
  const share=guiShare;
  if(!share||share.stopping)return;
  share.stopping=true;
  const pending=share.tab.bridgeBusy;
  try{await share.tab.native('bridgeStop',{grant:share.grant})}
  catch(error){share.stopping=false;throw error}
  if(guiShare===share)share.tab.forgetBridge();
  activeTab.toast('AI 連携を停止しました。'+(pending?'処理中の変更は反映されることがあります。':''));
};

actions.shareAI=async()=>{
  if(!editable()||guiShare)return;
  toast('');
  const owner=state.doc;
  const options=el('div','shareOptions');
  options.append(el('strong','',owner.file),
    el('span','','表示中のタブのファイル名とページ情報を共有します。追加で許可する操作を選んでください。'));
  const fields={};
  for(const [key,label] of [
    ['text','本文・検索結果・OCR の取得'],
    ['images','ページや画像の取得（見える文字も含む）'],
    ['edit','編集・OCR 下書きの変更・元に戻す']
  ]){
    const row=el('label'),input=el('input');
    input.type='checkbox';input.name=key;input.disabled=key!=='edit'&&!owner.extract;
    fields[key]=input;
    row.append(input,document.createTextNode(label));options.append(row);
  }
  options.append(el('span','note','文字編集と OCR には本文の許可、画像編集には画像の許可も必要です。AI に送った内容は外部で処理される場合があります。許可は最長 1 時間で切れます。'));
  if(!await promptUser('AI 連携（MCP）',options,['キャンセル','このタブを許可']))return;
  if(!editable()||guiShare||state.doc!==owner||state.cmd||dropping)return;
  const permissions=Object.fromEntries(Object.entries(fields).map(([k,v])=>[k,v.checked]));
  const {grant,code,seconds}=await busy('AI 連携を開始しています…',()=>native('bridgeStart',{permissions}));
  const share=guiShare={tab,grant,version:0};
  share.timer=setTimeout(()=>{if(guiShare===share)run(actions.stopAI)},seconds*1000);
  const stop=header.querySelector('#stopAI');
  stop.hidden=false;stop.title=owner.file+' の AI 連携を停止';
  tab.node.classList.add('sharing');revealTab();
  const panel=el('div','shareOptions'),field=el('input');
  field.readOnly=true;field.value=code;field.spellcheck=false;field.autocomplete='off';
  field.setAttribute('aria-label','接続コード');field.onclick=()=>field.select();
  panel.append(el('strong','',owner.file),field,
    el('span','','この画面を閉じ、信頼できる MCP クライアントの pdf_attach_gui にコードを渡してください。'),
    el('span','note','コードは再表示できません。タブを切り替えると連携は一時停止します。文書を閉じるか「AI 連携を停止」を押すとコードは無効になります。'));
  const dialog=promptUser('接続コード',panel,['閉じる','コピーして閉じる']);
  field.focus();field.select();
  const copyCode=await dialog;
  field.value='';panel.replaceChildren();
  if(copyCode&&guiShare===share)await copy(code);
};

// PDF rev can repeat after undo. Manual OCR changes do not change it at all.
// Compare a compact draft snapshot and the local document epoch before every
// command. Automatic background indexing should not invalidate an edit.
function bridgeVersion(share,changed=false){
  const signature=JSON.stringify([state.epoch,state.doc.rev,state.doc.dirty,state.doc.file,
    $('includeOCR').checked,snapshotOCR()]);
  if(changed||share.signature!==signature){
    share.signature=signature;
    share.version++;
  }
  return share.version;
}

function bridgeMeta(){
  // Internal undo links and transient review data must not be sent to the AI.
  const {file,rev,sizes,bytes,printDpi,protected:locked,extract,printOnly,rights,temporary,
    undo,redo,dirty,ocrSaved}=state.doc;
  return {file,rev,sizes,bytes,printDpi,protected:locked,extract,printOnly,rights,temporary,
    undo,redo,dirty,ocrSaved};
}

const aiChanges={
  pages:'ページを編集しました',image:'画像を編集しました',overlay:'文字を編集しました',
  undo:'変更を元に戻しました',redo:'変更をやり直しました',ocrApply:'OCR を反映しました',
  ocrRecognize:'認識結果を追加しました',ocrCorrect:'認識結果を訂正しました',
  ocrClear:'認識結果をクリアしました',ocrExclude:'自動 OCR の対象を変更しました'
};

async function bridgeExecute(op,body){
  switch(op){
    case 'info':return bridgeMeta();
    case 'content':case 'render':case 'imageBoxes':case 'figureBoxes':case 'objectBoxes':
    case 'imagePng':case 'areaPng':case 'ocr':case 'angle':case 'ocrFind':
      if(!state.doc.extract)throw new Error('この文書では内容を取得できません。');
      if(op==='ocrFind')return request(op,{...body,ocrSearch:searchOCRScope(body.page)});
      return request(op,body);
    case 'ocrRecognize':case 'ocrCorrect':case 'ocrClear':case 'ocrExclude':case 'ocrList':case 'ocrApply':{
      // Applying clears the drafts, so capture their pages first.
      const ocrPages=op==='ocrApply'?snapshotOCR()?.manual.filter(r=>r.pending).map(r=>r.draft.page):[];
      const value=await handleBridgeOCR(op,body);
      return op==='ocrApply'?{...bridgeMeta(),ocrPages}:value;
    }
    case 'pages':case 'image':case 'overlay':case 'undo':case 'redo':{
      // Undo can bring back the AI's own corrected draft. Protect human
      // drafts, and reject any operation that would prompt to discard edits.
      if(!ocr.applied&&(ocr.flat.some(l=>changed(l)&&!l.bridgeEdited)||
          [...ocr.pages.values()].some(r=>!r.bridgeDraft)||losesCorrections(op,body)))
        throw new Error('画面に未反映の OCR 下書きがあります。先に反映またはクリアしてください。');
      const page=body.action==='move'&&op==='pages'?body.at:body.action==='blank'?(body.at??0)+1:
        body.page??body.pages?.[0]??body.textEdit?.page??body.lines?.[0]?.page??state.page;
      if(!await mutate(op,body,page))throw new Error('編集を中止しました。');
      return bridgeMeta();
    }
    default:throw new Error('許可されていない操作です。');
  }
}

async function bridgeCall({grant,ticket,op,body,version,changes}){
  const share=guiShare;
  const key={grant,ticket};
  let locked=false;
  try{
    // Ask the host again after message delivery. A tab may have closed, the
    // grant may have been revoked, or a queued request may have timed out.
    await native('bridgeBegin',key);
    if(guiShare!==share||share.stopping||!editable()||share.tab!==tab||share.grant!==grant)
      throw new Error('AI 連携を許可したタブを表示してください。');
    if(state.cmd||tab.bridgeBusy||dropping||dragging||$('dialog').open)
      throw new Error('画面で操作中です。処理が終わってからやり直してください。');
    if(op!=='info'&&(body.rev!==state.doc.rev||version!==bridgeVersion(share)))
      throw new Error('画面で文書または OCR 下書きが変更されました。文書情報を再取得してください。');
    if(changes&&(editModified()||ocr.selecting||state.mode==='print'&&printUncommitted))
      throw new Error('画面で編集中です。先に変更を反映またはキャンセルしてください。');
    delete body.rev;
    if(changes){
      locked=true;tab.bridgeBusy=true;tab.bridgePreviewFailed=false;tab.root.inert=true;
    }
    const epoch=state.epoch;
    const value=await bridgeExecute(op,body);
    if(guiShare!==share||share.stopping||!editable()||(!changes&&epoch!==state.epoch))
      throw new Error('対象の文書が変更されました。');
    if(changes)toast('AI 連携　'+aiChanges[op]+(tab.bridgePreviewFailed?'。プレビューを更新できませんでした。':''));
    await native('bridgeReply',{...key,value,version:bridgeVersion(share,changes)});
  }catch(error){
    await native('bridgeReply',{...key,error:String(error.message||error)}).catch(()=>{});
  }finally{
    if(locked){tab.root.inert=false;tab.bridgeBusy=false}
  }
}
Object.assign(tab,{bridgeCall,forgetBridge});
