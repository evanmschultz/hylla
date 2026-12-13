import {execFileSync} from 'node:child_process';
import {mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
const path = name => fileURLToPath(new URL(name,import.meta.url));
const read = name => readFileSync(path(name),'utf8');
const reference=read('../option-4-machine/index.html');
// Keep Preact core and its JSX factory, but no hooks, option content or player.
const runtime=reference.match(/<script type="module">(var A,Kn,X,[\s\S]*?)var ie,L,tn,On,dn=/)?.[1];
if(!runtime?.includes('function Bt(')||!runtime.includes('function t(')) throw Error('Option 4 runtime boundaries changed; review before building.');
const credit=read('README.md').split('## Preact license\n')[1]?.trim();
if(!credit?.includes('THE SOFTWARE IS PROVIDED')) throw Error('Missing runtime license');
const temp=mkdtempSync(join(tmpdir(),'edges-run-'));
try {
 execFileSync(process.execPath,[path('../../../../app/node_modules/typescript/bin/tsc'),'--ignoreConfig','--strict','--target','es2022','--module','esnext','--moduleDetection','legacy','--types','','--outDir',temp,path('player.ts')],{stdio:'inherit'});
 const player=readFileSync(join(temp,'player.js'),'utf8');
 const data=JSON.parse(read('content.json'));
 const title=data.meta.title.replaceAll('&','&amp;').replaceAll('<','&lt;');
 writeFileSync(path('index.html'),`<!doctype html>\n<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover"><meta name="color-scheme" content="light dark"><title>${title}</title><style>${read('style.css')}</style></head><body><div id="app"></div><div id="peek-root"></div><noscript>Enable JavaScript to play the runs.</noscript><script type="application/json" id="data">${JSON.stringify(data).replaceAll('<','\\u003c')}</script><script>/* Preact\n${credit}\n*/\nconst Preact=(()=>{${runtime};return {jsx:t,render:Bt}})();\n${player}</script></body></html>\n`);
 console.log('Built standalone edge machine.');
} finally { rmSync(temp,{recursive:true,force:true}); }
