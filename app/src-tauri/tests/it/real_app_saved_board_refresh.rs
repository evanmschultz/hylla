//! The REAL desktop app keeps a readable card while a board refresh fails,
//! then catches up when the refresh works again. The failure comes from the
//! `wdio` build's board refresh fault (`src/wdio_board_refresh.rs`), armed
//! for the one card this test seeds; the browser suite covers the same notice
//! on the devserver (`app/tests/e2e/board-card-load-error.spec.ts`).
//!
//! Opt-in: it opens a window, so it is `#[ignore]`d and a default run reports
//! it SKIPPED. Asked for, it runs or fails as NOT RUN, never passes unrun. The
//! app runs on its own fresh data dir, never the developer's.

#![cfg(target_os = "macos")]

use crate::real_app;

use std::{path::Path, time::Duration};

use camino::Utf8PathBuf;
use hylla_work::{Author, DeclaredColumns, NewCard, NewQuestion, WorkGraph, WorkLimits};
use real_app::{wdio_bin, RealApp};
use serde_json::json;

async fn seed(data: &Path) -> String {
    let mut cascade = hylla_config::Cascade::new();
    hylla_config::push_shipped_defaults(&mut cascade).expect("shipped settings");
    let db = Utf8PathBuf::from_path_buf(data.join("work.db")).expect("utf8 path");
    let graph = WorkGraph::open_at(&db, &cascade).await.expect("work db");
    let card = graph
        .create_card(
            NewCard {
                key: format!("saved-refresh-{}", uuid::Uuid::new_v4()),
                author: Author::new("orchestrator").expect("author"),
                title: "Refresh fixture".into(),
                column: "waiting_on_human".into(),
                body: String::new(),
                to: vec![],
            },
            &DeclaredColumns::new(["waiting_on_human"]).expect("column"),
        )
        .await
        .expect("card");
    graph
        .ask(
            &card.id,
            NewQuestion {
                key: "refresh-question".into(),
                author: Author::new("orchestrator").expect("author"),
                title: "Keep this draft?".into(),
                body: format!(
                    "Thread-only witness.\n\n{}The last paragraph of the saved question.",
                    "A paragraph in the saved question.\n\n".repeat(80)
                ),
                refs: vec![],
                to: vec![],
                terminal: None,
            },
            &WorkLimits::resolve(&cascade).expect("limits"),
            &[],
        )
        .await
        .expect("question");
    card.id.to_string()
}

const DOM: &str = r#"
const done = arguments[arguments.length-1];
const test = id => document.querySelector(`[data-testid="${id}"]`);
const body = test('kanban-card-body');
const tile = [...document.querySelectorAll('button[aria-label]')].find(b => b.ariaLabel.startsWith('Open Refresh fixture'));
const notices = [...document.querySelectorAll('[data-testid="kanban-stale"]')];
const notice = notices[0];
const saved = notices.length === 1 && notice.getAttribute('role') === 'status' && /^Saved .+\. The board could not be read from your computer, so this may be out of date\.$/.test(notice.textContent.trim());
const visible = el => {
  if (!el) return false;
  const r = el.getBoundingClientRect();
  return r.width > 0 && r.height > 0 && r.left >= 0 && r.top >= 0 && r.right <= innerWidth+1 && r.bottom <= innerHeight+1 && el.checkVisibility() && (el.matches(':disabled') || el.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2)));
};
const question = body?.innerText.includes('Keep this draft?') && body.innerText.includes('Thread-only witness.');
const passage = text => {
  if (!body) return null;
  const nodes = document.createTreeWalker(body, NodeFilter.SHOW_TEXT);
  while (nodes.nextNode()) {
    const node = nodes.currentNode;
    const i = node.data.indexOf(text);
    if (i < 0) continue;
    const range = document.createRange();
    range.setStart(node, i);
    range.setEnd(node, i + text.length);
    const rect = range.getBoundingClientRect();
    const clip = body.getBoundingClientRect();
    const hit = document.elementFromPoint(rect.x + rect.width / 2, rect.y + rect.height / 2);
    return {below: rect.top >= clip.bottom, seen: rect.height > 0 && rect.top >= clip.top && rect.bottom <= clip.bottom && hit && node.parentElement.contains(hit)};
  }
  return null;
};
const late = passage('The last paragraph of the saved question.');
const ok = value => done({ok: !!value, notices: notices.map(n => n.textContent), card: !!body});
"#;

async fn see(app: &RealApp, what: &str, step: &str) {
    app.until_ok(what, Duration::from_secs(35), &format!("{DOM}\n{step}"))
        .await;
}

async fn signal(app: &RealApp, card: &str, event: &str, ack: &str) {
    let result = app.run_async_with(r"
const [card, event, ack, done] = arguments;
const core = window.__TAURI_INTERNALS__;
(async () => {
  let resolve;
  const received = new Promise(r => { resolve = r; });
  const handler = core.transformCallback(e => { if (e.payload === card) resolve(true); });
  const id = await core.invoke('plugin:event|listen', {event:ack, target:{kind:'Any'}, handler});
  let timer;
  try {
    await core.invoke('plugin:event|emit', {event, payload:card});
    return await Promise.race([received, new Promise(r => {timer=setTimeout(() => r(false),5000);})]);
  } finally {
    clearTimeout(timer);
    await core.invoke('plugin:event|unlisten', {event:ack,eventId:id});
    core.unregisterCallback(handler);
  }
})().then(done,e=>done(String(e)));", json!([card,event,ack])).await;
    assert_eq!(result, json!(true), "{ack} for {card}: {result}");
}

/// Opens the board on a healthy read and reaches the fixture tile by Tab, as a
/// person would, then opens it with Return. `matched` is whether the native
/// board read already holds the seeded card.
async fn open_fixture_tile(app: &RealApp, matched: bool) {
    see(
        app,
        "healthy board setup",
        &format!(
            r#"
const view = test('kanban-board');
const opener = document.querySelector('[data-panel-id="board"]');
const rect = tile?.getBoundingClientRect();
const reached = !!view && view.checkVisibility() && view.getClientRects().length > 0;
const present = !!tile && !!view?.contains(tile);
const shown = present && visible(tile);
const readMatched = {};
const state = {{ok:reached && readMatched && present && !notice, boardOpen:reached,
  nativeReadMatched:readMatched, tilePresent:present, tileVisible:shown,
  tileRect:rect?.toJSON() ?? null, openerPressed:opener?.getAttribute('aria-pressed') ?? null}};
if (!reached && !opener) document.querySelector('aside[data-folded="true"] > button')?.click();
else if (!reached && opener?.getAttribute('aria-pressed') === 'false') opener.click();
done(state);"#,
            matched
        ),
    )
    .await;
    let geometry = format!(
        "{DOM}\n{}",
        r#"
const r = tile.getBoundingClientRect(), strip = tile.closest('[data-column-strip]'), s = strip.getBoundingClientRect();
const left=Math.max(0,s.left,r.left), right=Math.min(innerWidth,s.right,r.right), top=Math.max(0,s.top,r.top), bottom=Math.min(innerHeight,s.bottom,r.bottom);
const hit = document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);
done({viewport:[innerWidth,innerHeight], strip:s.toJSON(), scroll:[strip.scrollLeft,strip.scrollTop], tile:r.toJSON(), intersection:{left,top,width:Math.max(0,right-left),height:Math.max(0,bottom-top)}, hit:hit && [hit.tagName,hit.getAttribute('data-testid'),hit.getAttribute('aria-label')], focused:document.activeElement===tile, visible:visible(tile)});"#
    );
    let report = app.app.home().join("board-navigation-input.json");
    let mut state = app.run_async(&geometry).await;
    println!("before Board keyboard navigation: {state}");
    while state["focused"] != true || state["visible"] != true {
        app.native_input(
            &report,
            json!({"kind":"key","window":"main","chars":"\t","key_code":48}),
        )
        .await;
        state = app.run_async(&geometry).await;
        println!("after Board Tab: {state}");
    }
    app.native_input(
        &report,
        json!({"kind":"key","window":"main","chars":"\r","key_code":36}),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens the real app: set HYLLA_REALAPP_BIN and HYLLA_REALAPP_SHOT_DIR, run with --run-ignored only"]
async fn saved_board_notice_scrolls_with_the_card_until_refresh_recovers() {
    let bin = wdio_bin("saved_board_notice_scrolls_with_the_card_until_refresh_recovers");
    let shots = std::env::var_os(real_app::SHOT_DIR_ENV)
        .expect("native acceptance requires an owned capture directory");
    let shots = Path::new(&shots);
    assert!(
        shots.is_dir(),
        "native capture directory must already exist"
    );
    let data = tempfile::tempdir_in(crate::real_app::fixture_root()).expect("fresh data");
    let card = seed(data.path()).await;
    let app = RealApp::launch_with_env(
        &bin,
        data.path(),
        &[("HYLLA_WDIO_BOARD_REFRESH_CARD", card.clone())],
    )
    .await;
    let healthy = app
        .run_async_with(
            r#"
const [id, done] = arguments;
window.__TAURI_INTERNALS__.invoke('hylla_kanban_board', {}).then(board => done({
  matched: board.free_cards.some(c => c.id === id && c.title === 'Refresh fixture'),
  count: board.free_cards.length
}), () => done({readFailed:true}));"#,
            json!([card]),
        )
        .await;
    println!("healthy native board read of per-run seed: {healthy}");
    tokio::time::timeout(
        Duration::from_secs(35),
        open_fixture_tile(&app, healthy["matched"] == true),
    )
    .await
    .unwrap_or_else(|_| {
        real_app::bound_expired("healthy board and reachable fixture tile: not within 35 s")
    });
    let reply = app.run_async_with(r#"
const [id,done]=arguments;
window.__TAURI_INTERNALS__.invoke('hylla_kanban_card',{cardId:id}).then(r=>{
 const c=r.free_card, q=c?.questions?.find(q=>q.title==='Keep this draft?');
 done({id:c?.id, qid:q?.id, title:!!q, first:q?.body?.includes('Thread-only witness.')===true,last:q?.body?.includes('The last paragraph of the saved question.')===true});
},()=>done({readFailed:true}));"#, json!([card])).await;
    println!("native detail control: {reply}");
    assert!(
        reply["id"] == card
            && reply["title"] == true
            && reply["first"] == true
            && reply["last"] == true,
        "native detail differs from seed: {reply}"
    );
    let inspect = format!(
        r#"
const selected=test('kanban-card-detail')?.dataset.cardId;
const row=[...(body?.querySelectorAll('[data-question-id]')??[])].find(el=>el.dataset.questionId==={qid});
const outer=row?.querySelector('[data-entry-head] [data-fold-press]');
const more=[...(row?.querySelectorAll('[data-fold]')??[])].find(el=>el.querySelector('[data-fold-label]')?.textContent.trim()==='Full question')?.querySelector('[data-fold-press]');
const expanded=el=>el?.getAttribute('aria-expanded')??null;
const state={{selected, row:!!row, title:row?.innerText.includes('Keep this draft?')??false, first:row?.innerText.includes('Thread-only witness.')??false, last:row?.innerText.includes('The last paragraph of the saved question.')??false, outer:expanded(outer), full:expanded(more)}};
const baseline=selected==={card} && state.title && state.first && state.last && !notice;
if(selected==={card} && state.outer==='false') outer.click();
else if(selected==={card} && state.full==='false') more.click();
done({{...state,ok:baseline}});"#,
        qid = reply["qid"],
        card = json!(card)
    );
    let probe = format!("{DOM}\n{inspect}");
    println!("initial detail rendering: {}", app.run_async(&probe).await);
    app.until_ok(
        "healthy selected card thread",
        Duration::from_secs(35),
        &probe,
    )
    .await;
    app.run("document.querySelector('[data-testid=kanban-card-back]').click(); return true;")
        .await;
    see(
        &app,
        "back on the healthy board",
        "ok(!body && visible(tile) && !notice);",
    )
    .await;
    signal(
        &app,
        &card,
        "wdio-board-refresh-arm",
        "wdio-board-refresh-armed",
    )
    .await;
    see(
        &app,
        "one saved notice on the board",
        "ok(!body && visible(tile) && saved && visible(notice));",
    )
    .await;
    app.screenshot(&shots.join("saved-board-notice.png")).await;
    app.run("document.querySelector('button[aria-label^=\"Open Refresh fixture\"]').click(); return true;").await;
    let controls = r#"
const detail = test('kanban-card-detail');
const send = [...(detail?.querySelectorAll('button') ?? [])].find(b => (b.getAttribute('aria-label') ?? b.textContent.trim()) === 'Send reply');
const box = send?.closest('form')?.querySelector('textarea');
const fold = detail?.querySelector('[data-testid="composer-fold"]');
"#;
    see(&app,"initial saved notice in card", &format!("{controls}\nok(detail?.dataset.cardId==={} && saved && body?.contains(notice) && visible(notice));",json!(card))).await;
    app.screenshot(&shots.join("saved-card-before-disclosure.png"))
        .await;
    let clip = r#"
const b=body.getBoundingClientRect(), n=notice.getBoundingClientRect();
const left=b.left+body.clientLeft, top=b.top+body.clientTop, right=left+body.clientWidth, bottom=top+body.clientHeight;
const overlap=(x,y,X,Y)=>[Math.max(0,Math.min(n.right,X)-Math.max(n.left,x)),Math.max(0,Math.min(n.bottom,Y)-Math.max(n.top,y))];
const both=overlap(Math.max(0,left),Math.max(0,top),Math.min(innerWidth,right),Math.min(innerHeight,bottom));
const px=Math.max(n.left,left,0)+both[0]/2,py=Math.max(n.top,top,0)+both[1]/2;
const segment=both.every(v=>v>0)&&notice.contains(document.elementFromPoint(px,py));
const metrics={focus:[document.activeElement?.tagName,document.activeElement?.getAttribute('data-testid')],scrollTop:body.scrollTop,body:[left,top,right,bottom],notice:n.toJSON(),bodyOverlap:overlap(left,top,right,bottom),viewportOverlap:overlap(0,0,innerWidth,innerHeight),both,segment,box:visible(box),send:visible(send)};
"#;
    let snapshot = format!("{DOM}\n{controls}\n{clip}\ndone(metrics);");
    let stale_probe = format!(
        r#"{DOM}
{controls}
const selected=detail?.dataset.cardId, row=body?.querySelector('[data-question-id]');
const outer=row?.querySelector('[data-entry-head] [data-fold-press]');
const full=[...(row?.querySelectorAll('[data-fold]')??[])].find(el=>el.querySelector('[data-fold-label]')?.textContent.trim()==='Full question')?.querySelector('[data-fold-press]');
const ex=el=>el?.getAttribute('aria-expanded')??null;
const measure=el=>{{if(!el)return null;const r=el.getBoundingClientRect();return {{rect:r.toJSON(), intersection:[Math.max(0,Math.min(innerWidth,r.right)-Math.max(0,r.left)),Math.max(0,Math.min(innerHeight,r.bottom)-Math.max(0,r.top))],visible:visible(el)}};}};
const state={{selected,outer:ex(outer),full:ex(full),composer:ex(fold),question:!!question,late:!!late,noticeMatches:saved,inside:!!body?.contains(notice),notice:measure(notice),box:measure(box),send:measure(send),viewport:[innerWidth,innerHeight]}};
if(selected==={id}){{if(ex(outer)==='false')outer.click();else if(ex(full)==='false')full.click();else if(ex(fold)==='false')fold.click();}}
done({{...state,ok:selected==={id} && state.full==='true' && state.question && state.late && saved && state.inside && visible(box) && visible(send)}});"#,
        id = json!(card)
    );
    println!(
        "initial saved controls: {}",
        app.run_async(&stale_probe).await
    );
    app.until_ok(
        "saved card disclosure and reply controls",
        Duration::from_secs(35),
        &stale_probe,
    )
    .await;
    println!(
        "expanded saved controls: {}",
        app.run_async(&stale_probe).await
    );
    let target = app.run("const b=document.querySelector('[data-testid=kanban-card-body]'),r=b.getBoundingClientRect(),x=Math.floor(r.x+r.width/2),y=Math.floor(r.y+r.height/2),hit=document.elementFromPoint(x,y);return {x,y,inside:b.contains(hit),hit:[hit?.tagName,hit?.className],scrollTop:b.scrollTop,scrollHeight:b.scrollHeight,clientHeight:b.clientHeight};").await;
    println!("wheel target: {target}");
    assert_eq!(target["inside"], true);
    let x = target["x"].as_i64().expect("x");
    let y = target["y"].as_i64().expect("y");
    let start = target["scrollTop"].as_f64().expect("scrollTop");
    app.wheel(x, y, -600).await;
    see(&app,"wheel up moves the card body",&format!("{controls}\n{clip}\ndone({{...metrics,ok:body.scrollTop < {start} && visible(box) && visible(send)}});")).await;
    see(&app, "saved notice segment in thread", &format!("{controls}\n{clip}\ndone({{...metrics,ok:saved && question && body.contains(notice) && segment && visible(box) && visible(send)}});")).await;
    app.screenshot(&shots.join("saved-card-before-scroll.png"))
        .await;
    let before = app.run_async(&snapshot).await;
    let offset = before["scrollTop"].as_f64().expect("pre-scroll offset");
    app.wheel(x, y, 600).await;
    see(&app,"wheel down takes notice out of thread",&format!("{controls}\n{clip}\ndone({{...metrics,ok:saved && question && body.contains(notice) && body.scrollTop > {offset} && n.bottom <= top && visible(box) && visible(send)}});")).await;
    app.screenshot(&shots.join("saved-card-after-scroll.png"))
        .await;
    // Create through the command without updating the board view locally.
    app.run("document.querySelector('[data-testid=kanban-card-back]').click(); return true;")
        .await;
    let witness = format!("witness-{}", uuid::Uuid::new_v4());
    let wrote = app.run_async_with(r#"
const [key,seed,done]=arguments, invoke=(cmd,args)=>window.__TAURI_INTERNALS__.invoke(cmd,args);
const title='Arrived during failure', body='Only the recovered card has this detail.';
const read=async()=>(await invoke('hylla_kanban_board',{})).free_cards;
(async()=>{
 const initial=await read(); const owner=initial.find(c=>c.id===seed);
 if(!owner || initial.some(c=>c.title===title)) return {ok:false,stage:'precondition'};
 let outcome=null,refusal=null;
 try {outcome=await invoke('hylla_card_create',{request:{key,title,body,column:owner.column,to:[owner.author]}});}
 catch(e){const safe=v=>typeof v==='string'?v.replace(/(?:\/[^\s,;]+)+/g,'<path>').slice(0,240):null;refusal={code:safe(e?.code),error:safe(e?.error),detail:safe(e?.detail),alreadySaved:e?.already_saved===true,fields:Object.keys(e??{})};}
 const matches=(await read()).filter(c=>c.id.endsWith('/'+key)&&c.title===title&&c.body===body);
 return {ok:matches.length===1 && (!outcome || outcome.card_id===matches[0].id), matches:matches.length, id:matches[0]?.id, refusal};
})().then(done,()=>done({ok:false,stage:'owned read failed'}));"#,json!([witness,card])).await;
    println!("witness confirmation: {wrote}");
    assert_eq!(wrote["ok"], true, "witness confirmation: {wrote}");
    let fresh = "document.querySelector('button[aria-label^=\"Open Arrived during failure\"]')";
    see(
        &app,
        "saved board still excludes new card",
        &format!("ok(saved && !body && visible(tile) && !{fresh});"),
    )
    .await;
    signal(
        &app,
        &card,
        "wdio-board-refresh-clear",
        "wdio-board-refresh-cleared",
    )
    .await;
    see(
        &app,
        "real refreshed board shows the new card",
        &format!("ok(!body && !notice && visible({fresh}));"),
    )
    .await;
    app.run(&format!("{fresh}.click(); return true;")).await;
    see(&app, "recovered card detail is readable", r#"
const details = test('kanban-card-details');
const closed = details?.matches('[aria-expanded="false"]') ? details : details?.querySelector('[aria-expanded="false"]');
if (closed) closed.click();
ok(!notice && passage('Only the recovered card has this detail.')?.seen);"#).await;
    drop(app.end().await);
}
