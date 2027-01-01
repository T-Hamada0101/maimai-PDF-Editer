// This state belongs to a tab. Never turn untrusted PDF text into HTML or an href.
const safety={pages:new Map(),shown:new Set(),input:[],report:null,timer:0,job:null};
function resetSafety(notes=[]){
  clearTimeout(safety.timer);
  safety.scan=null;
  safety.pages.clear();safety.shown.clear();
  safety.report=null;safety.input=notes;
  $('linkNotice').hidden=true;
  safetyStatus();
}
function safetyLevel(link){
  return link.unmatched?0:link.level;
}
function safetyStatus(){
  const foot=$('safetyFoot'),report=safety.report;
  const current=state.doc&&state.mode==='read'?opening().filter(Boolean).map(n=>safety.pages.get(n)):[];
  const partial=current.some(p=>p?.missing||p?.links.some(l=>l.unmatched))||!!report&&report.pages!==report.total;
  const risk=Math.max(0,...current.flatMap(p=>p?.links.map(safetyLevel)||[]));
  const caution=safety.input.length||report?.notes.length||report?.alerts||risk;
  const label=risk>=2?'警告':caution?'注意':partial?'未確認':report?'詳細済':'簡易済';
  foot.dataset.level=risk>=2?'high':caution?'warn':partial?'unknown':report?'full':'basic';
  foot.querySelector('span').textContent=label;
  foot.title='PDF の検査結果　'+label+'（クリックで詳細検査）';
  foot.setAttribute('aria-label',foot.title);
}
function safetySummary(report){
  const box=el('div','safetySummary');
  box.append(el('strong','',report.pages===report.total?'詳細検査の結果':'詳細検査は途中までです'),
    el('p','',report.pages+' / '+report.total+' ページ　リンク '+report.count+' 件　注意・未照合 '+report.alerts+' 件'));
  for(const note of report.notes)box.append(el('p','checkReason',note));
  if(!report.notes.length&&report.pages===report.total)box.append(el('p','','検査範囲に注意点は見つかりませんでした。'));
  box.append(el('small','','注釈と取得できる本文、文書の動作や添付などを確認しました。画像内の文字・QRコード、すべての圧縮データや転送後のサイトは確認できません。'));
  return box;
}
async function detailedSafety(target,ticket){
  try{
    return await busy('PDF を検査しています…',async task=>{
      task.inspection=target;
      return target.native('safetyDetail',ticket==null?{rev:state.doc.rev}:{ticket});
    },true);
  }catch(e){
    return {pages:0,total:'?',count:0,alerts:0,notes:['未確認　'+e.message]};
  }
}
// The pending document is still held by the broker, including during review.
async function reviewedInput(target,meta,insert=false){
  if(meta?.reviewTicket==null)return meta;
  const ticket=meta.reviewTicket,verb=insert?'挿入する':'隔離したまま開く';
  let consumed=false;
  try{
    const choice=await promptUser('詳細検査をしますか？',meta.reasons.join('\n')+'\n\n心当たりのない添付ファイルは開かないでください。',['キャンセル',verb,'詳細検査（推奨）']);
    if(!choice)return null;
    let report;
    if(choice===2){
      report=await detailedSafety(target,ticket);
      const proceed=report.pages===report.total&&await promptUser('PDF の検査',safetySummary(report),['キャンセル',verb]);
      if(!proceed){
        if(report.pages!==report.total)await promptUser('検査を完了できませんでした',safetySummary(report),['閉じる']);
        return null;
      }
    }
    const result=await busy('PDF を読み込んでいます…',()=>target.native('reviewProceed',{ticket}));
    consumed=true;
    if(!insert)result.inputReview={notes:meta.reasons,report};
    else result.insertWarnings=meta.reasons;
    return result;
  }finally{
    if(!consumed)await target.native('reviewCancel',{ticket}).catch(()=>{});
  }
}
function safeLabel(text){
  return String(text||'').replace(/[\p{Cf}\p{Cc}]/gu,'�').slice(0,255);
}
function linkDescription(item){
  return item.dest?'文書内の '+item.dest+' ページへ':[
    item.host||item.mail||'外部リンクをブロック',...item.notes
  ].join('　');
}
async function inspectLink(page,index,record){
  const valid=()=>usable()&&state.mode==='read'&&state.hand&&opening().includes(page)&&safety.pages.get(page)===record&&!state.cmd&&!tab.bridgeBusy;
  if(!valid()||space||ignoreClick)return;
  const item=record.links[index];
  if(item.dest)return go(item.dest);
  const body={page,index,generation:record.generation};
  const panel=el('div','safetySummary');
  const field=(key,value)=>{
    if(!value)return;
    const line=el('div','linkField');line.append(el('small','',key),el('bdi','',value));panel.append(line);
  };
  field('接続先ホスト（ASCII）',item.host);
  if(item.unicode!==item.host)field('国際化ドメイン',item.unicode);
  if(item.domain!==item.host)field('登録ドメイン',item.domain);
  field('紙面の文字',safeLabel(item.label).split(/[?#]/)[0]||'照合できません');
  field('リンク先（パラメーターを除く）',item.preview);
  field('転送先の候補（未接続）',item.nested?.join('、'));
  field('メールアドレス',item.mail);
  for(const reason of item.notes)panel.append(el('p','checkReason',reason));
  if(item.level===3){
    const choice=await promptUser('リンクを開きません',panel,item.mail?['閉じる','アドレスをコピー']:['閉じる']);
    if(choice&&item.mail&&valid())await request('copy',{text:item.mail});
    return;
  }
  const choice=await promptUser(item.level>=2?'リンク先に注意してください':'リンク先を確認',panel,['閉じる','URL 全体を確認']);
  if(!choice||!valid())return;
  const {address,token}=await request('linkAddress',body);
  if(!valid())return;
  const full=el('div','safetySummary');
  full.append(el('strong','',item.host),el('p','fullAddress',address),el('small','','接続先で別のサイトに転送されることがあります。URL には個人情報が含まれる場合があります。'));
  const action=await promptUser('外部サイト　'+(item.level>=2?'要注意':'接続前の確認'),full,['キャンセル','URL をコピー','ブラウザーで開く']);
  if(!valid()||action!==2)await native('linkCancel').catch(()=>{});
  if(!valid())return;
  if(action===1)await request('copy',{text:address});
  if(action===2)await busy('接続先を再確認しています…',()=>request('openLink',{...body,token}));
}
function drawLinks(page,record){
  const paper=layer(page)?.parentElement;
  if(!paper)return;
  paper.querySelector('.linkMap')?.remove();
  if(!record.links.length||!state.hand)return;
  const map=el('div','linkMap');
  record.links.forEach((link,index)=>{
    for(const box of link.boxes){
      const b=button('','','','pdfLink');
      b.dataset.risk=safetyLevel(link);
      b.title=linkDescription(link);b.setAttribute('aria-label',b.title);
      b.onclick=()=>run(()=>inspectLink(page,index,record));
      place(b,box,page);map.append(b);
    }
  });
  paper.append(map);
}
// A click during the debounce window should not silently disappear.
listen($('viewport'),'click',e=>{
  if(state.mode!=='read'||!state.hand||space||state.cmd||ignoreClick||e.target.closest('button'))return;
  const n=Number(e.target.closest('.page')?.dataset.leaf);
  if(!n||safety.pages.has(n))return;
  const [x,y]=documentPoint(e,n),frame=state.frame;
  const inspect=safety.scan;
  if(!inspect)return;
  clearTimeout(safety.timer);
  run(async()=>{
    await inspect();
    const record=safety.pages.get(n);
    if(frame!==state.frame||!record)return;
    const i=record.links.findIndex(l=>l.boxes.some(([a,b,c,d])=>x>=a&&x<=c&&y>=b&&y<=d));
    if(i>=0)await inspectLink(n,i,record);
  });
});
function scheduleSafety(frame){
  clearTimeout(safety.timer);
  $('linkNotice').hidden=true;
  safety.scan=null;
  if(state.mode!=='read'||!usable()){safetyStatus();return}
  const visible=opening().filter(Boolean);
  for(const page of visible){
    const record=safety.pages.get(page);
    if(record)drawLinks(page,record);
  }
  safetyStatus();
  const valid=()=>frame===state.frame&&usable()&&state.mode==='read';
  const scan=async()=>{
    if(!valid())return;
    while(safety.job){await safety.job.catch(()=>{});if(!valid())return}
    if(state.cmd||displayRead||tab.bridgeBusy){safety.timer=setTimeout(scan,150);return}
    for(const page of visible){
      if(safety.pages.has(page))continue;
      let record;
      try{
        safety.job=request('safetyPage',{page});
        record=await safety.job;
      }catch{record={missing:true,links:[]}}
      finally{safety.job=null}
      if(!valid())return;
      if(safety.pages.size>=16)safety.pages.delete(safety.pages.keys().next().value);
      safety.pages.set(page,record);
      drawLinks(page,record);
    }
    safetyStatus();
    const flags=visible.filter(page=>!safety.shown.has(page)&&safety.pages.get(page)?.links.some(l=>safetyLevel(l)>=2));
    if(!flags.length)return;
    const flagged=flags.flatMap(n=>safety.pages.get(n).links).filter(l=>safetyLevel(l)>=2);
    flags.forEach(n=>safety.shown.add(n));
    const notice=$('linkNotice');
    notice.querySelector('span').textContent='要注意のリンク '+flagged.length+' 件　'+flagged[0].notes[0];
    notice.hidden=false;
  };
  safety.scan=scan;
  safety.timer=setTimeout(scan,200);
}
actions.safety=async()=>{
  if(!usable())return;
  const box=el('div','safetySummary');
  box.append(el('strong','',safety.input.length?'簡易検査で注意点があります':'読み込み時の簡易検査で異常は見つかりませんでした'));
  for(const reason of safety.input)box.append(el('p','checkReason',reason));
  if(state.mode==='read')for(const page of opening().filter(Boolean)){
    const result=safety.pages.get(page);
    box.append(el('p','',page+' ページ　'+(!result||result.missing?'リンク未確認':'リンク '+result.links.length+' 件')));
    for(const item of result?.links||[])box.append(el('div','checkReason',linkDescription(item)));
  }
  if(safety.report)box.append(safetySummary(safety.report));
  box.append(el('p','','詳細検査は全ページを対象にします。サイトへの接続は行いません。ウイルスや詐欺の有無は保証できません。'));
  if(await promptUser('PDF の検査',box,['閉じる','詳細検査'])){
    const report=await detailedSafety(tab);
    safety.report=report;safetyStatus();
    await promptUser('PDF の検査',safetySummary(report),['閉じる']);
  }
};
actions.locateSafety=()=>{
  $('linkNotice').hidden=true;
  const target=$('stage').querySelector('.pdfLink[data-risk="2"],.pdfLink[data-risk="3"]');
  if(target)target.focus();
  else return actions.safety();
};
actions.dismissSafety=()=>{$('linkNotice').hidden=true};
