// 便携恢复与资料库替换：真实组件挂载，只替换外部 IPC 数据和时序。
import assert from 'node:assert/strict';
import { componentTest, mount, flush, resetStore, useAppStore } from './harness.mjs';
import { installBackend, seedFromRows, mkRow, setPlan, resetPlan, invokeCount, deferred } from './fixtures.mjs';
const { act, createElement } = await import('react');
// 本域会改变startupView和当前设置页；结束时恢复进入前状态与IPC计划，
// 不能让紧随的IME/焦点测试隐式继承starred筛选或about页。
const libraryTest = (name, body) => componentTest(name, async (t) => {
  const before = { settings: { ...useAppStore.getState().settings }, settingsTab: useAppStore.getState().settingsTab };
  try { await body(t); }
  finally { resetPlan(); await act(async () => useAppStore.setState(before)); }
});

const setup = () => {resetPlan(); installBackend(); resetStore(); seedFromRows([mkRow({id:101,title:'旧库文章'})]);};

libraryTest('普通设置原子patch：未回读的远端别键更新保留，失败后同键较新意图仍生效',async()=>{
  setup();let db={fontSize:16,themeMode:'dark',lineHeight:180};const sent=[];
  setPlan({get_app_settings:()=>Promise.resolve({...db}),patch_app_settings:({patch})=>{sent.push(patch);db={...db,...patch};return Promise.resolve({...db});}});
  await act(async()=>useAppStore.getState().bootstrapSettings());
  db={...db,themeMode:'light'}; // 后端先改变别键，但事件/回读尚未到达。
  await act(async()=>useAppStore.getState().updateSettings({fontSize:18}));await flush(3);
  assert.deepEqual(sent,[{fontSize:18}]);
  assert.equal(db.themeMode,'light');assert.equal(useAppStore.getState().settings.themeMode,'light');
  let count=0;setPlan({patch_app_settings:({patch})=>{if(++count===1)return Promise.reject({message:'保存失败'});db={...db,...patch};return Promise.resolve({...db});}});
  await act(async()=>{useAppStore.getState().updateSettings({fontSize:19});useAppStore.getState().updateSettings({fontSize:20});});await flush(5);
  assert.equal(db.fontSize,20);assert.equal(useAppStore.getState().settings.fontSize,20);
  assert.equal(db.themeMode,'light');
});

libraryTest('恢复忙态：App整体inert、Esc/Ctrl+,/读藏快捷键不穿透，完成后正常关闭设置',async(t)=>{
  setup();const restoreGate=deferred();t.after(()=>restoreGate.resolve({path:'test.flxb',digest:'x',sizeBytes:1,sources:0,articles:0,starred:0,missingBodies:0}));
  setPlan({restore_portable_backup:()=>restoreGate.promise});
  const {default:App}=await import('../../src/App.tsx');const entry=await mount(createElement(App));await flush(8);
  await act(async()=>{useAppStore.setState({settingsOpen:true,settingsTab:'about',activeArticleId:'101',portableBackup:{busy:null,preview:{path:'test.flxb',info:{digest:'x'}},result:null,error:null,refreshFailed:false}});});
  let task;await act(async()=>{task=useAppStore.getState().restorePortableBackup();});await flush(3);
  assert.ok(entry.container.querySelector('[inert] #appRoot'),'主产品树真实inert');
  assert.ok(document.body.querySelector('[aria-label="正在恢复资料库"]'));
  await act(async()=>{for(const init of [{key:'Escape'},{key:',',ctrlKey:true},{key:'s'},{key:'m'}])document.dispatchEvent(new window.KeyboardEvent('keydown',{...init,bubbles:true,cancelable:true}));});
  assert.equal(useAppStore.getState().settingsOpen,true);
  assert.equal(invokeCount('set_starred'),0);assert.equal(invokeCount('set_read'),0);
  await act(async()=>{restoreGate.resolve({path:'test.flxb',digest:'x',sizeBytes:1,sources:0,articles:0,starred:0,missingBodies:0});await task;});await flush(5);
  assert.equal(useAppStore.getState().libraryRestoreBusy,false);
  await act(async()=>useAppStore.getState().closeSettings());assert.equal(useAppStore.getState().settingsOpen,false);
});

// SUI-A1：成功恢复后的数据代际也约束Reader提示/重试及嵌套链；body stamp只保护缓存写。
const { bodyCacheMod } = await import('./harness.mjs');
const { setCurrentRows, invokeCalls } = await import('./fixtures.mjs');
const RESTORE_INFO = {path:'D:/tests/reader-generation.flxb',sizeBytes:100,digest:'b'.repeat(64),sources:1,articles:1,starred:1,missingBodies:0};
const oldRow = () => mkRow({id:101,title:'旧资料库正文',url:'https://old.example/101',contentHtml:'<p>阅读全文</p>'});
const newRow = () => mkRow({id:90001,title:'新资料库正文',url:'https://new.example/90001',contentHtml:'<p>新正文</p>',isStarred:true});
function readerRestoreSetup(overrides={}) {
  setup();seedFromRows([oldRow(),mkRow({id:102,title:'同库另一篇'})]);
  useAppStore.setState(s=>({activeArticleId:'101',settings:{...s.settings,markReadOnOpen:false,defaultOpenMode:'fulltext'},
    portableBackup:{busy:null,preview:{path:RESTORE_INFO.path,info:{digest:RESTORE_INFO.digest}},result:null,error:null,refreshFailed:false}}));
  setPlan({restore_portable_backup:()=>{setCurrentRows([newRow()]);return Promise.resolve(RESTORE_INFO);},...overrides});
}
async function commitRestore() {
  await act(async()=>useAppStore.getState().restorePortableBackup());await flush(3);
  assert.equal(useAppStore.getState().portableBackup.refreshFailed,false,useAppStore.getState().portableBackup.error??'');
  assert.equal(useAppStore.getState().libraryGeneration,1);
  assert.deepEqual(useAppStore.getState().entries.map(e=>e.id),['90001']);
}
function seedOldBody() {bodyCacheMod.applyBodyRow('101',oldRow(),bodyCacheMod.markBodyLoading('101'),{aiSummary:'',translatedContent:''});}
const settledFulltext = (outcome) => outcome==='degraded'
  ? {html:'',degraded:true,reason:'旧库降级'} : {html:'<p>旧库全文成功</p>',degraded:false,contentId:99,contentRevision:1};

for(const outcome of ['success','missing','reject']) libraryTest(`SUI-A1详情迟到/${outcome}：成功恢复后不再嵌套提取、写旧正文或登记旧重试`,async(t)=>{
  const gate=deferred();t.after(()=>gate.resolve(null));readerRestoreSetup({get_article:()=>gate.promise});
  await act(async()=>useAppStore.getState().ensureArticleContent('101',{extractFulltext:true,allowDetached:true}));await flush(2);
  assert.equal(invokeCount('get_article'),1);await commitRestore();
  const notices=useAppStore.getState().toasts.map(x=>x.text);
  await act(async()=>outcome==='reject'?gate.reject({message:'旧库详情拒绝'}):gate.resolve(outcome==='missing'?null:oldRow()));await flush(3);
  assert.deepEqual(useAppStore.getState().errors,[]);
  assert.deepEqual(useAppStore.getState().toasts.map(x=>x.text),notices);
  assert.equal(invokeCount('extract_fulltext'),0,'旧详情成功也不能开始后继全文请求');
  assert.equal(bodyCacheMod.getBodyEntry('101'),undefined);
  assert.deepEqual(useAppStore.getState().entries.map(e=>e.id),['90001']);
});

for(const entry of ['manual','automatic']) for(const outcome of ['success','degraded','reject']) libraryTest(`SUI-A1全文迟到/${entry}/${outcome}：恢复后无旧完成提示、降级重试或失败回调`,async(t)=>{
  const gate=deferred();t.after(()=>gate.resolve(null));readerRestoreSetup({get_article:()=>Promise.resolve(oldRow()),extract_fulltext:()=>gate.promise});
  await act(async()=>{if(entry==='manual'){seedOldBody();useAppStore.getState().extractCurrentArticle();}else useAppStore.getState().ensureArticleContent('101',{extractFulltext:true});});await flush(3);
  assert.equal(invokeCount('extract_fulltext'),1);await commitRestore();
  const notices=useAppStore.getState().toasts.map(x=>x.text);
  await act(async()=>outcome==='reject'?gate.reject({message:'旧库全文拒绝'}):gate.resolve(settledFulltext(outcome)));await flush(3);
  assert.deepEqual(useAppStore.getState().errors,[]);
  assert.deepEqual(useAppStore.getState().toasts.map(x=>x.text),notices);
  assert.equal(bodyCacheMod.getBodyEntry('101'),undefined);
  assert.equal(useAppStore.getState().showFulltext,false);
});

for(const outcome of ['success','missing','reject']) libraryTest(`SUI-A1批量正文迟到/${outcome}：旧批次不覆盖新库loading或正文`,async(t)=>{
  const gate=deferred();t.after(()=>gate.resolve([]));readerRestoreSetup({get_articles:()=>gate.promise});
  await act(async()=>useAppStore.getState().hydrateArticleContent(['101']));await flush(2);await commitRestore();
  const stamp=bodyCacheMod.markBodyLoading('90001');
  await act(async()=>outcome==='reject'?gate.reject({message:'旧库批次拒绝'}):gate.resolve(outcome==='missing'?[]:[oldRow()]));await flush(3);
  assert.equal(bodyCacheMod.getBodyEntry('90001').state,'loading');
  assert.equal(bodyCacheMod.getBodyEntry('90001').contentRevision,stamp);
  assert.equal(bodyCacheMod.getBodyEntry('101'),undefined);
  assert.deepEqual(useAppStore.getState().errors,[]);
  assert.equal(bodyCacheMod.applyBodyRow('90001',newRow(),stamp,{aiSummary:'',translatedContent:''}),true);
  assert.equal(bodyCacheMod.getBodyEntry('90001').content,'<p>新正文</p>');
});

for(const entry of ['detail','manual','automatic']) libraryTest(`SUI-A1已捕获重试/${entry}：同代可重试，恢复后旧闭包不能再invoke旧ID`,async()=>{
  readerRestoreSetup({get_article:()=>entry==='detail'?Promise.reject({message:'详情失败'}):Promise.resolve(oldRow()),
    extract_fulltext:()=>Promise.resolve(settledFulltext('degraded'))});
  await act(async()=>{if(entry==='manual'){seedOldBody();useAppStore.getState().extractCurrentArticle();}else useAppStore.getState().ensureArticleContent('101',{extractFulltext:true});});await flush(3);
  const retry=useAppStore.getState().errors.find(e=>e.key===`reader:${entry==='detail'?'content':'fulltext'}:101`).action.run;
  setPlan({get_article:()=>Promise.resolve({...oldRow(),contentHtml:'<p>完整RSS</p>'}),extract_fulltext:()=>Promise.resolve(settledFulltext('success'))});
  const command=entry==='detail'?'get_article':'extract_fulltext';const before=invokeCount(command);
  await act(async()=>retry());await flush(3);assert.equal(invokeCount(command),before+1,'当前资料库内离屏重试仍有效');
  await commitRestore();const after=invokeCount(command);
  await act(async()=>retry());await flush(3);
  assert.equal(invokeCount(command),after,'资料库替换后即使外部保留旧闭包也不得继续请求旧ID');
  assert.deepEqual(useAppStore.getState().errors,[]);
});

for(const entry of ['detail','fulltext']) libraryTest(`SUI-A1恢复失败/${entry}：未换代的迟到错误和重试保持可见有效`,async(t)=>{
  const gate=deferred();t.after(()=>gate.resolve(null));readerRestoreSetup({get_article:()=>gate.promise,extract_fulltext:()=>gate.promise,
    restore_portable_backup:()=>Promise.reject({code:'stalePreview',message:'未提交恢复'})});
  await act(async()=>{if(entry==='fulltext'){seedOldBody();useAppStore.getState().extractCurrentArticle();}else useAppStore.getState().ensureArticleContent('101',{extractFulltext:true});});await flush(2);
  await act(async()=>useAppStore.getState().restorePortableBackup());assert.equal(useAppStore.getState().libraryGeneration,0);
  await act(async()=>gate.reject({message:'原库请求失败'}));await flush(3);
  const retry=useAppStore.getState().errors.find(e=>e.key===`reader:${entry==='detail'?'content':'fulltext'}:101`);assert.ok(retry,'恢复未提交不能吞掉当前库错误');
  setPlan({get_article:()=>Promise.resolve({...oldRow(),contentHtml:'<p>完整RSS</p>'}),extract_fulltext:()=>Promise.resolve(settledFulltext('success'))});
  await act(async()=>retry.action.run());await flush(3);
  assert.equal(bodyCacheMod.getBodyEntry('101').state,'ready');assert.equal(useAppStore.getState().activeArticleId,'101');
});

for(const entry of ['detail','fulltext']) libraryTest(`SUI-A1普通切篇/${entry}：同库旧文章失败仍可按原ID重试且不抢当前选择`,async(t)=>{
  const gate=deferred();t.after(()=>gate.resolve(null));readerRestoreSetup({get_article:()=>gate.promise,extract_fulltext:()=>gate.promise});
  await act(async()=>{if(entry==='fulltext'){seedOldBody();useAppStore.getState().extractCurrentArticle();}else useAppStore.getState().ensureArticleContent('101',{extractFulltext:true});});await flush(2);
  await act(async()=>useAppStore.getState().selectArticle('102'));assert.equal(useAppStore.getState().libraryGeneration,0);
  await act(async()=>gate.reject({message:'离屏文章失败'}));await flush(3);
  const error=useAppStore.getState().errors.find(e=>e.key===`reader:${entry==='detail'?'content':'fulltext'}:101`);assert.ok(error);
  setPlan({get_article:()=>Promise.resolve({...oldRow(),contentHtml:'<p>完整RSS</p>'}),extract_fulltext:()=>Promise.resolve(settledFulltext('success'))});
  await act(async()=>error.action.run());await flush(3);
  const command=entry==='detail'?'get_article':'extract_fulltext';
  assert.equal(invokeCalls.filter(x=>x.cmd===command).at(-1).args.id??invokeCalls.filter(x=>x.cmd===command).at(-1).args.articleId,101);
  assert.equal(useAppStore.getState().activeArticleId,'102');assert.equal(useAppStore.getState().showFulltext,false);
  assert.equal(bodyCacheMod.getBodyEntry('101').state,'ready');
});
