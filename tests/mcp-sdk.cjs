// Official MCP TypeScript SDK v1 compatibility test. No network or printer use.
'use strict';
const assert = require('node:assert/strict');
const { createHash } = require('node:crypto');
const { mkdtempSync, copyFileSync, readFileSync } = require('node:fs');
const { tmpdir } = require('node:os');
const { resolve, join } = require('node:path');
const { Client } = require('@modelcontextprotocol/sdk/client/index.js');
const { StdioClientTransport } = require('@modelcontextprotocol/sdk/client/stdio.js');

const exe = resolve(process.argv[2]);
const input = resolve(process.argv[3] || join(__dirname, '../manual/demo.pdf'));
const root = mkdtempSync(join(resolve(process.argv[4] || tmpdir()), 'pdf-mcp-sdk-'));
const digest = file => createHash('sha256').update(readFileSync(file)).digest('hex');
const original = join(root, '見本.pdf');
copyFileSync(input, original);
const client = new Client({name:'pdf-editor-smoke', version:'1.0.0'});
const transport = new StdioClientTransport({
  command:exe, args:['--mcp','--root',root,'--allow-text','--allow-images','--allow-write'],
  stderr:'inherit'
});

async function main(){
  try {
    await client.connect(transport);
    const info = client.getServerVersion();
    assert.equal(info.name,'maimai-pdf-editor');
    await client.ping();
    const {tools} = await client.listTools();
    const names = new Set(tools.map(t=>t.name));
    assert.equal(names.size,tools.length);
    for (const name of ['pdf_open','pdf_close','pdf_text_edit','pdf_ocr','pdf_save_as','pdf_print_preview','pdf_attach_gui']){
      assert.ok(names.has(name),name);
    }
    const call = async (name,args={},onprogress=undefined)=>{
      const result = await client.callTool({name,arguments:args},undefined,{timeout:120000,onprogress});
      assert.equal(result.isError,false,name+' '+JSON.stringify(result.structuredContent));
      assert.deepEqual(JSON.parse(result.content[0].text),result.structuredContent);
      return result;
    };
    const data = async (...args)=>(await call(...args)).structuredContent;
    const bind = doc=>({document_id:doc.document_id,revision:doc.revision});
    const opened = await data('pdf_open',{path:'見本.pdf'});
    assert.equal(opened.revision,1);
    const image = (await call('pdf_render',{...bind(opened),page:1,edge:480})).content[1];
    assert.equal(image.mimeType,'image/png');
    assert.ok(image.data.startsWith('iVBOR'));
    const edited = await data('pdf_text_edit',{...bind(opened),page:1,action:'add',
        bbox:[12,12,240,33],text:'MCP validation 2027',color:[35,56,112]});
    assert.ok(edited.revision>opened.revision && edited.dirty);
    const stale = await client.callTool({name:'pdf_undo',arguments:bind(opened)});
    assert.ok(stale.isError);
    assert.equal(stale.structuredContent.code,'conflict');
    const undone = await data('pdf_undo',bind(edited));
    const redone = await data('pdf_redo',bind(undone));
    assert.ok(redone.revision>undone.revision && undone.revision>edited.revision);
    const progress=[];
    const saved = await data('pdf_save_as',{...bind(redone),path:'result.pdf'},p=>progress.push(p.progress));
    assert.deepEqual(progress,[0,1,2]);
    assert.equal(saved.dirty,false);
    await data('pdf_close',bind(saved));
    assert.equal(digest(original),digest(input));
    const again=await data('pdf_open',{path:'result.pdf'});
    assert.notEqual(again.document_id,saved.document_id);
    const text=await data('pdf_text',{...bind(again),page:1});
    assert.ok(text.text.includes('MCP validation 2027'));
    const found=await data('pdf_search',{...bind(again),term:'mcpvalidation'});
    assert.ok(found.hits.length>0);
    await data('pdf_close',bind(again));
    console.log(JSON.stringify({sdk:'v1',server:info,tools:tools.length,progress,verified:true,root}));
  } finally {
    await client.close();
  }
}
main().catch(e=>{console.error(e);process.exitCode=1;});
