// The browser receives an immutable, one-use PNG mapping. Keep ordinary data
// URLs for the existing image cache, including revisions and print previews.
let canSharePreview=false;
function sharedPreviewEnabled(settings){
  return canSharePreview&&settings?.sharedPreview===true;
}
function receivePreview(event){
  const id=event.additionalData?.preview;
  const slot=pending.get(id);
  let buffer;
  try{
    buffer=event.getBuffer();
    if(!slot)return;
    // A read-only mapping must never be written to, even in place.
    const url='data:image/png;base64,'+new Uint8Array(buffer).toBase64();
    slot.resolve(url);
  }catch{
    canSharePreview=false;
    if(slot?.retry)slot.retry();
    else slot?.reject(new Error('ページ画像を受け取れませんでした。もう一度表示してください。'));
  }finally{
    pending.delete(id);
    if(buffer){
      try{chrome.webview.releaseBuffer(buffer)}catch{canSharePreview=false}
    }
  }
}
if(typeof Uint8Array.prototype.toBase64==='function'&&typeof chrome.webview.releaseBuffer==='function'){
  try{
    chrome.webview.addEventListener('sharedbufferreceived',receivePreview);
    canSharePreview=true;
  }catch{} // Older runtimes continue to use JSON replies.
}
