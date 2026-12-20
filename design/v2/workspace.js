'use strict';
// Standalone model. All actions stay in memory. No Telegram or filesystem access.
const $ = s=>document.querySelector(s)
const esc = s=>String(s??'').replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]))
const paths={
 plane:'M3 10 21 3l-5 18-5-7-8-4Zm8 4 6-7M11 14v5l3-3',
 library:'M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z',
 task:'M3 13v6a1 1 0 0 0 1 1h16a1 1 0 0 0 1-1v-6h-5l-2 3h-4l-2-3H3Zm9-10v8m-4-4 4 4 4-4',
 sub:'M8 5a8 8 0 1 0 8 0M5 2a12 12 0 0 0-2 17M19 2a12 12 0 0 1 2 17M15 12a3 3 0 1 1-6 0 3 3 0 1 1 6 0',
 settings:'m10 3-1 3-3 1-2-1-2 4 2 2v2l-2 2 2 4 3-1 3 1 1 3h4l1-3 3-1 2 1 2-4-2-2v-2l2-2-2-4-3 1-3-1-1-3h-4ZM15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0',
 folder:'M2 7V5q0-1 1-1h6l2 3h10q1 0 1 1v10q0 2-2 2H4q-2 0-2-2V7h9',
 plus:'M5 12h14M12 5v14',pause:'M7 5h3v14H7zM14 5h3v14h-3z',go:'M6 4l13 8-13 8z',
 edit:'M13 5 4 14l-1 5 5-1L20 6l-4-4-3 3 4 4M12 21h9',
 clock:'M12 6v6l4 2M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0',
 refresh:'M21 4v6h-6M3 20v-6h6M4 8a9 9 0 0 1 17 2M20 16a9 9 0 0 1-17-2',
 search:'M21 21l-5-5M18 10a8 8 0 1 1-16 0 8 8 0 0 1 16 0',
 right:'m9 5 7 7-7 7',back:'m10 5-7 7 7 7m-7-7h18',x:'m6 6 12 12M6 18 18 6',
 video:'M4 4h16v16H4zM10 9l5 3-5 3z',
 audio:'M9 17V5l11-2v12M9 9l11-2M9 18c0 3-6 4-6 1s6-4 6-1Zm11-2c0 3-6 4-6 1s6-4 6-1Z',
 photo:'M3 3h18v18H3zM3 16l6-6 5 5 3-3 4 4M17 7a1.5 1.5 0 1 1-3 0 1.5 1.5 0 1 1 3 0',
 file:'M5 2h9l5 5v15H5zM14 2v6h5M8 12h8M8 16h8',
 bot:'M5 7h14q2 0 2 2v9q0 2-2 2H5q-2 0-2-2V9q0-2 2-2ZM12 3v4M8 12v2m8-2v2M10 17h4',
 info:'M12 11v6m0-10v.1M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0',
 filter:'M3 6h18M6 12h12M9 18h6',tick:'m4 12 5 5L20 6',download:'M12 3v12m-5-5 5 5 5-5M4 17v4h16v-4'
}
const icon=k=>k?`<svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="${paths[k]}"/></svg>`:''
const tile=(i,color='')=>`<span class="tile ${color}">${icon(i)}</span>`
const btn=(act,label,i='',cls='')=>`<button type="button" data-act="${act}" class="${cls}">${icon(i)}${label}</button>`
const link=(act,label)=>btn(act,label,'','link')
const status=(label,cls='')=>`<span class="status ${cls}">${label}</span>`
const header=(title,desc,actions='')=>`<header><div><h1>${title}</h1>${desc?`<p>${desc}</p>`:''}</div><div class="actions">${actions}</div></header>`
const note=(text,warn=false,i='info')=>`<div class="${warn?'alert':'info'}">${icon(i)}<div class="grow">${text}</div></div>`
const facts=rows=>'<dl>'+rows.map(([k,v])=>`<dt>${k}</dt><dd>${v}</dd>`).join('')+'</dl>'
const blank=(t,s='')=>`<div class="empty"><h3>${t}</h3>${s}</div>`
const opts=(list,value)=>list.map(x=>`<option ${x===value?'selected':''}>${esc(x)}</option>`).join('')
const search=title=>`<label class="search">${icon('search')}<input id="search" type="search" aria-label="${title}" placeholder="${title}" value="${esc(query)}"></label>`
const navNames={library:'资源库',task:'下载任务',sub:'自动订阅',settings:'设置'}
const media=['视频','图片','音频','文档','其他']
const channels=['山野放映室','城市漫游指南','深夜电台','设计资料库','旅行手记']
const examplePosts=['北境徒步日记','城市光影合集','潮汐与风声','版式练习手册','四季旅途']
const artTypes=['video','photo','audio','file','photo']
const colors=['','teal','violet','sand','rose']
const modes=['仅跟踪新帖','最近 30 天及新帖','全部历史及新帖']
const duplicate=['跳过已下载的文件','重复文件另存']
const flags=['监听中','下载中','等待时段','已暂停']
const prefs={dir:'D:\\Downloads',dup:duplicate[0],parallel:3,proxy:'使用系统代理'}
let subs=channels.slice(0,4).map((name,id)=>({
 id,name,source:name,kind:'频道',color:colors[id],ico:artTypes[id],on:id!==3,
 main:[[],['图片'],[],['文档']][id],comments:[['视频'],[],['音频'],[]][id],
 range:modes[[2,0,0,1][id]],dir:prefs.dir+'\\'+name,dup:duplicate[0],filter:'',
 start:id===2?'22:00':'',end:id===2?'07:00':'',check:id===0?70:0,
 saved:[94,38,22,12][id],skip:[88,2,0,6][id],gb:['11.0','2.6','1.4','0.8'][id],
 time:['15:17','15:15','昨天 23:42','12 月 13 日'][id]
}))
let tasks=[
 {id:0,title:'街角的冬日光影',sid:1,state:'进行中',done:6,count:10,ico:'photo',size:'1.2 / 2.0 GB',time:'15:15'},
 {id:1,title:'极地影像 · 第 3 辑',state:'待我处理',done:2,count:5,ico:'bot',size:'680 MB',time:'15:12',issue:'原文件引用已失效，需要补充原机器人入口。'},
 {id:2,title:'山谷里的风',state:'自动重试',done:3,count:8,ico:'audio',size:'90 MB',time:'15:08'},
 {id:6,title:'长途旅行影像集',state:'等待空间',done:2,count:6,ico:'video',size:'2.1 GB',time:'15:07'},
 {id:3,title:'北境徒步日记',sid:0,state:'已完成',done:3,count:3,ico:'video',size:'860 MB',time:'15:06'},
 {id:4,title:'构图与排版手册',state:'已暂停',done:1,count:4,ico:'file',size:'180 MB',time:'14:38'},
 {id:5,title:'北境公路 · 首辑',sid:0,state:'已完成',done:9,skip:2,count:11,ico:'video',size:'1.5 GB',time:'昨天'}
].map(t=>({...t,dir:subs.find(r=>r.id===t.sid)?.dir||prefs.dir,dup:prefs.dup}))
let page='sub', sid=0, tab='全部', query='', scope=null, batch=[], modalHandler, draft, lastPage, timer
const panel=$('#panel'),root=$('#main')
const byId=id=>subs.find(s=>s.id===Number(id))
const getTask=id=>tasks.find(t=>t.id===Number(id))
function toast(msg){clearTimeout(timer);$('#notice').textContent=msg;timer=setTimeout(()=>$('#notice').textContent='',4100)}
function modal(title,body,action='',handler=null){
 modalHandler=handler
 panel.innerHTML=`<header><h2 id="panel-title">${esc(title)}</h2><button class="ghost" aria-label="关闭" data-act="close">${icon('x')}</button></header><div class="stack pad">${body}</div><footer>${btn('close',action?'取消':'关闭')}${action?btn('confirm',action,'','primary'):''}</footer>`
 if(!panel.open)panel.showModal()
 panel.scrollTop=0
}
function nav(){
 const count=tasks.filter(t=>t.state==='待我处理').length
 const item=k=>`<button class="nav ${(page==='editor'?(draft.once?'task':'sub'):page)===k?'on':''}" data-act="nav:${k}">${icon(k)}${navNames[k]}${k==='task'&&count?`<em aria-label="${count} 项待我处理">${count}</em>`:''}</button>`
 $('#sidebar').innerHTML=`<div class="brand row"><span class="logo">${icon('plane')}</span><span>Telegram 资源台</span></div>
 ${btn('once','新建下载','plus','primary')}<nav>${['library','task','sub'].map(item).join('')}</nav>
 <div class="navBottom">${item('settings')}<div class="profile row"><span class="avatar">林</span><div><strong>林安</strong><br>${status('已连接','good')}</div></div>
 <div class="demo">模拟数据 · 仅预览${btn('reset','重置','','ghost')}</div></div><div class="compactMark">仅预览 · 模拟数据</div>`
}
function go(to,id=null){
 if(panel.open)panel.close()
 page=to;scope=id;tab='全部';query='';render();root.focus();scrollTo(0,0)
}
function render(){
 nav()
 if(page==='editor'){editor();return}
 if(page==='settings'){settings();return}
 if(page==='sub')root.innerHTML=header('自动订阅','持续跟踪频道或指定主帖，有新内容时自动下载。',btn('new','新建订阅','plus','primary'))+
 `<div class="toolbar"><div id="tabs" class="tabs"></div>${search('搜索订阅或频道')}</div><div id="body"></div>`
 if(page==='task')root.innerHTML=(scope===null?'':btn('returnSub','返回订阅','back','ghost back'))+
 header(scope===null?'下载任务':esc(byId(scope).name)+' · 下载记录','每批下载只列一次，订阅空闲时不会出现在队列里。',scope===null?(batch.length?btn('undoAll','恢复本次暂停','','primary'):btn('all','暂停全部','pause')):'')+
 `<div class="toolbar"><div id="tabs" class="tabs"></div>${search('搜索任务或来源')}</div><div id="body"></div>`
 if(page==='library')root.innerHTML=header('资源库','这里是已收录的主帖。收录不会自动下载文件。',btn('import','导入频道','plus','primary'))+
 `<div class="toolbar"><div class="tabs" id="tabs"></div>${search('搜索主帖、标签或频道')}</div><div id="body"></div>`
 lists()
}
function tabs(items){$('#tabs').innerHTML=items.map(([k,n])=>`<button aria-pressed="${tab===k}" data-act="tab:${k}" class="${tab===k?'on':''}">${k} <span class="count">${n}</span></button>`).join('')}
const matches=(...s)=>query.toLowerCase().split(/\s+/).every(w=>s.join(' ').toLowerCase().includes(w))
const noMatch=()=>blank('当前条件下没有记录',link('clear','清除筛选'))
function lists(){
 const body=$('#body')
 if(page==='task')return downloadList(body)
 if(page==='library')return library(body)
 const res=subs.filter(s=>matches(s.name,s.source,s.dir))
 tabs([['全部',res.length],['已启用',res.filter(s=>s.on).length],['已暂停',res.filter(s=>!s.on).length]])
 const rows=res.filter(s=>tab==='全部'||s.on===(tab==='已启用'))
 if(!rows.length){body.innerHTML=noMatch();return}
 if(!rows.some(s=>s.id===sid))sid=rows[0].id
 body.innerHTML=`<div class="layout"><div class="list">${rows.map(s=>`<button class="entry ${sid===s.id?'on':''}" aria-pressed="${sid===s.id}" data-act="select:${s.id}"><span class="row">${tile(s.ico,s.color)}<span class="grow"><strong class="ellipsis">${esc(s.name)}</strong><span class="sub ellipsis">${content(s)}</span></span>${live(s)}</span><span class="path">${icon('folder')}<span class="ellipsis">${esc(s.dir)}</span></span></button>`).join('')}</div><section id="detail" tabindex="-1" class="box pad">${inspector(byId(sid))}</section></div>`
}


function content(s){
 return [[s.main,'主帖'],[s.comments,'评论']].filter(([arr])=>arr.length).map(([arr,label])=>label+(arr.length===5?'全部媒体':arr.join('、'))).join(' + ')||'尚未选择'
}
const timeText=s=>s.start?s.start+' – '+s.end+(s.end<s.start?'（次日）':'')+' · 北京时间':'全天'
const related=s=>tasks.filter(t=>t.sid===s.id)
const outside=s=>s.start&&(s.start<s.end?('15:20'<s.start||'15:20'>=s.end):('15:20'<s.start&&'15:20'>=s.end))
function live(s){
 if(!s.on)return status(flags[3])
 if(outside(s))return status(flags[2])
 if(related(s).some(t=>t.state==='进行中'))return status(flags[1],'active')
 return status(flags[0],'good')
}
function inspector(s){
 const last=related(s)[0], waiting=outside(s)
 const recent=last?`<time>${last.time}</time><span>${esc(last.title)} · ${last.state} · 已保存 ${last.done}/${last.count}</span>`:''
 return `<div class="spread"><div class="grow"><h2>${esc(s.name)}</h2><div class="sub break">${s.kind} · ${esc(s.source)}</div></div>
 <div class="actions">${btn('edit','编辑','edit')}${btn('toggle',s.on?'暂停订阅':'启用订阅',s.on?'pause':'go',s.on?'':'primary')}</div></div>
 <div class="metrics"><div><small>累计保存</small><strong>${s.saved} <small>个</small></strong></div><div><small>跳过重复</small><strong>${s.skip} <small>个</small></strong></div><div><small>已保存大小</small><strong>${s.gb} <small>GB</small></strong></div></div>
 ${s.check?`<div class="info">${icon('refresh')}<div class="grow"><strong>${s.check} 条主帖${s.on&&!waiting?'将自动复查':'待自动复查'}</strong>${s.on&&!waiting?'部分内容暂时读不全，无需手动处理。':'订阅恢复并进入执行时段后继续。'}</div>${link('checks','查看原因')}</div>`:''}
 <div class="spread spaced"><h3>订阅内容</h3>${live(s)}</div>
 <div class="spaced">${facts([['下载范围',content(s)],['起始范围',s.range],...(s.filter?[['主帖包含',esc(s.filter)]]:[]),['执行时段',timeText(s)],['保存目录',esc(s.dir)],['重复文件',s.dup]])}</div>
 <hr><div class="spread"><h3>最近动态</h3>${link('log','查看下载记录 ›')}</div>
 <div class="trace"><time>${s.time}</time><span>${s.event||(!s.on?'已暂停，保留扫描位置':s.id===0?'检查了 72 条主帖':waiting?'本次检查结束':'已读取最新内容')}</span>${recent}</div>
 <div class="spread spaced"><span class="sub">${!s.on?'当前不会检查新内容':waiting?'下次从 '+s.start+' 开始检查':'下次检查约 15:21 · 北京时间'}</span>${s.on&&!waiting?link('scan','立即检查'):''}</div>`
}
function toggleSub(){
 const s=byId(sid),enable=!s.on
 modal(enable?'启用订阅':'暂停订阅',`<h3>${esc(s.name)}</h3>${enable?facts([['范围',s.range+' · '+content(s)],['目录',esc(s.dir)],['重复文件',s.dup],['执行时段',timeText(s)]]):''}
 ${note(enable?'从已确认的位置继续。手动暂停的批次仍然暂停。':'停止检查新内容和启动后续文件。已经开始的文件会完成，保留所有下载进度。') }`,enable?'确认启用':'确认暂停',()=>{
  s.on=enable;s.event=enable?'已恢复订阅':'已暂停订阅';s.time='15:20'
  for(const t of related(s)){
   if(!enable&&['进行中','自动重试','排队中'].includes(t.state)){t.ruleHold=t.state;t.state='已暂停'}
   else if(enable&&t.ruleHold){t.state=t.ruleHold;delete t.ruleHold}
  }
  batch=batch.filter(x=>x.s!==s)
  tab='全部';render();toast(enable?'已启用，按订阅时段检查':'订阅已暂停，扫描位置已保留')
 })
}
let returnState
function openLog(){
 returnState={sid,tab,query,scroll:scrollY};go('task',sid)
}
function backSub(){
 go('sub');if(returnState){({sid,tab,query}=returnState);render();scrollTo(0,returnState.scroll);returnState=null}
}
const tsource=t=>t.sid!=null?'订阅 · '+byId(t.sid).name:t.ico==='bot'?'机器人下载':t.from||'下载一次'
const canPause=t=>['排队中','进行中','自动重试','等待空间'].includes(t.state)
const tgroup=t=>canPause(t)&&t.state!=='进行中'?'等待中':t.state
const tAction=t=>t.ruleHold?'查看订阅':t.state==='待我处理'?'处理':t.state==='已完成'?'':t.state==='已暂停'?'继续':t.state==='等待空间'?'检查空间':'暂停'
function downloadList(body){
 const all=tasks.filter(t=>(scope===null||scope===t.sid)&&matches(t.title,tsource(t)))
 tabs(['全部','进行中','等待中','待我处理','已暂停','已完成'].map(k=>[k,all.filter(t=>k==='全部'||k===tgroup(t)).length]))
 const rows=all.filter(t=>tab==='全部'||tab===tgroup(t))
 if(!rows.length){body.innerHTML=scope!==null&&!all.length&&!query?blank('这条订阅还没有下载批次','发现符合条件的内容后会在这里显示。'):noMatch();return}
 body.innerHTML=`<div class="box"><div class="tablehead"><span>任务 / 来源</span><span>状态</span><span>保存进度</span><span style="text-align:right">操作</span></div>${rows.map(t=>{
 const manual=t.state==='待我处理',active=t.state==='进行中',done=t.state==='已完成'
 const stateHint=t.issue||(t.ruleHold?'订阅已暂停':t.state==='自动重试'?'网络中断 · 15:25 重试':active?'4 MB/s':t.state==='等待空间'?'D 盘还差 1.6 GB':t.time)
 return `<div class="item"><div class="row">${tile(t.ico,manual?'sand':done?'teal':'')}<div class="grow"><strong class="break">${esc(t.title)}</strong><small class="break">${esc(tsource(t))}</small></div></div>
 <div>${status(t.state,manual?'warn':active?'active':done?'good':'')}<small>${esc(stateHint)}</small></div>
 <div>${done&&t.skip?'已保存 '+t.done+' · 跳过 '+t.skip:'已保存 '+t.done+' / '+t.count}${active?`<div class="track"><i style="width:${Math.round(t.done/t.count*100)}%"></i></div>`:''}<small>${t.size}</small></div>
 <div class="actions">${tAction(t)?btn('act:'+t.id,tAction(t),'',manual?'primary':''):''}${link('task:'+t.id,'详情')}</div></div>`
 }).join('')}</div>`
}
function taskDetails(t){
 modal(t.title,`${facts([['来源',esc(tsource(t))],['状态',t.state],['文件',`已保存 ${t.done} · 跳过 ${t.skip||0} · 剩余 ${t.count-t.done-(t.skip||0)}`],['保存目录',esc(t.dir)],['重复文件',t.dup]])}
 ${t.issue?note(t.issue,true):''}${t.files?note(t.files.map(esc).join('、')):''}
 ${t.sid!=null?link('show:'+t.sid,'打开对应订阅'):''}
 ${t.state==='已暂停'&&t.sid==null?btn('del:'+t.id,'移除这个任务','','danger'):''}`,tAction(t),()=>taskAction(t))
}
function refreshTasks(msg){
 if(tab!=='全部'&&!tasks.some(t=>(scope===null||scope===t.sid)&&tgroup(t)===tab))tab='全部'
 render();toast(msg)
}
function taskAction(t){
 if(t.ruleHold){sid=t.sid;go('sub');return}
 if(t.issue){
  modal('补充原机器人入口',`<p>已保存的 2 项不会重下。只核对未完成的 3 项，保存后不会自动向机器人发送请求。</p>
  <label class="field">原资源入口<select id="botLink"><option>示例入口 · 原机器人 / 第 3 辑</option><option>示例入口 · 其他机器人</option></select></label><div id="invalidBot" class="bad" role="alert"></div>`,'核对并保存',()=>{
    if($('#botLink').selectedIndex){$('#invalidBot').textContent='与原机器人不一致，请选择原入口。';return false}
    t.state='已暂停';t.recovered=true;delete t.issue;tab='已暂停';refreshTasks('入口已核对。点击「继续」才会重新请求资源。')
  });return
 }
 if(t.state==='等待空间'){
  modal('检查存储空间',facts([['缓存盘','C 盘可用 32 GB'],['目标盘','D 盘可用 3.4 GB，需 5 GB']])+note('包含预留空间。空间足够后仅自动恢复因空间不足等待的任务。'),'模拟腾出 2 GB',()=>{t.state='排队中';refreshTasks('空间足够，已重新排队。')});return
 }
 if(t.state==='已暂停'&&t.recovered){
  modal('向原机器人请求资源？',note('这会发送原入口指令，按文件身份匹配后从剩余 3 项继续。'),'确认并继续',()=>{t.state='排队中';delete t.recovered;refreshTasks('已加入队列')});return
 }
 if(t.state==='已暂停'&&t.sid!=null&&!byId(t.sid).on){toast('请先启用对应订阅，再继续此批次。');return}
 if(t.state==='已暂停'){t.state=t.was==='等待空间'?'等待空间':t.was==='自动重试'?'自动重试':'排队中';batch=batch.filter(x=>x.t!==t)}
 else if(canPause(t)){t.was=t.state;t.state='已暂停'}
 refreshTasks(t.state==='已暂停'?'已保留断点，其他批次不受影响':'已恢复到'+t.state)
}
function bulk(){
 const resume=!!batch.length
 const items=resume?batch:[...subs.filter(s=>s.on).map(s=>({s})),...tasks.filter(canPause).map(t=>({t,prev:t.state}))]
 if(!items.length){toast('当前没有需要暂停的任务或订阅');return}
 modal(resume?'恢复本次暂停的项目':'暂停全部下载和订阅',facts([['下载批次',items.filter(x=>x.t).length+' 个'],['自动订阅',items.filter(x=>x.s).length+' 条']])+note('原来手动暂停的项目不会随本次操作恢复。已保存的内容和进度保留。'),
 resume?'确认恢复':'确认暂停',()=>{
  for(const {s,t,prev} of items){if(s){s.on=resume;s.event=resume?'已恢复订阅':'已暂停订阅';s.time='15:20'}else{t.was=prev;t.state=resume?prev:'已暂停'}}
  batch=resume?[]:items;tab='全部';refreshTasks((resume?'已恢复 ':'已暂停 ')+items.length+' 项，点击详情核对单项状态。')
 })
}


const postRanges=['仅跟踪新增评论','含现有内容及新增评论']
function startForm(once=false,existing=null,post=null){
 lastPage={page,sid,scope,query,tab,scroll:scrollY}
 draft=existing?structuredClone(existing):{id:null,once,kind:post?'指定主帖':'频道',main:[],comments:['视频'],source:post?post.name:'',dir:prefs.dir,range:post?postRanges[0]:modes[0],start:'',end:'',dup:prefs.dup,name:'',filter:''}
 draft.once=once;draft.dirty=false
 go('editor')
}
function backForm(){
 const pos=lastPage;({page,sid,scope,query,tab}=pos);render();scrollTo(0,pos.scroll)
}
const field=(label,k,v,extra='')=>`<label class="field">${label}<input name="${k}" value="${esc(v)}" ${extra}></label>`
const chips=(key,arr)=>`<div class="chips">${media.map(m=>`<label><input type="checkbox" name="${key}" value="${m}" ${arr.includes(m)?'checked':''}>${m}</label>`).join('')}</div>`
function editor(){
 const d=draft, bot=d.kind==='机器人',post=d.kind==='指定主帖',edit=d.id!==null
 const title=edit?'编辑订阅':d.once?'新建下载':'新建订阅'
 const kinds=['频道','指定主帖',...(d.once?['机器人']:[])]
 const ranges=d.once?(bot?['仅读当前页','从当前页自动翻页']:post?['仅此主帖']:['最近 30 天','全部可读历史','指定日期']):post?postRanges:modes
 if(!ranges.includes(d.range))d.range=ranges[0]
 root.innerHTML=btn('backForm','返回'+navNames[lastPage.page],'back','ghost back')+
 header(title,d.once?'只下载本次选中的文件。':'设置一次，之后按范围自动检查。')+
 `<form id="editForm" class="layout editor" autocomplete="off"><div class="box">
 <div class="pad stack"><div class="spread"><h3 class="sectionTitle">${icon('sub')}${d.once?'下载来源':'订阅来源'}</h3>
 ${edit?'<small>来源固定，如需更换请新建</small>':`<div class="tabs">${kinds.map(k=>`<button type="button" aria-pressed="${k===d.kind}" class="${k===d.kind?'on':''}" data-act="kind:${k}">${k}</button>`).join('')}</div>`}</div>
 <div class="spread"><label for="origin">${bot?'机器人入口（仅示例）':post?'主帖链接或已收录的主帖':'搜索频道或粘贴频道链接'}</label>
 ${!edit?`<div class="actions tight sub">试用示例${(bot?['示例机器人 · 摄影合集']:post?posts.slice(0,1).map(p=>p.name):channels.slice(-2)).map(k=>link('sample:'+k,k)).join('')}</div>`:''}</div>
 <input name="source" id="origin" list="suggestions" value="${esc(d.source)}" placeholder="${bot?'选择示例机器人，无需真实口令':post?'https://t.me/频道名/消息编号':'输入频道名、@用户名或 ID'}" maxlength="200" ${edit?'readonly':''}>
 <datalist id="suggestions">${opts(bot?['示例机器人 · 摄影合集']:post?posts.map(p=>p.name):channels,'')}</datalist>
 <label class="field">${bot?'采集范围':d.once?'读取范围':'从哪里开始'}<select name="range">${opts(ranges,d.range)}</select></label>
 <div id="rangeNote" class="sub"></div>
 <div class="grid" id="dates" hidden>${field('开始日期','from',d.from,'type="date"')+field('结束日期','to',d.to,'type="date"')}</div></div>
 <div class="pad stack"><h3 class="sectionTitle">${icon('filter')}下载内容</h3>
 ${!bot?`<fieldset id="mainPick"><legend>主帖附件</legend>${chips('main',d.main)}</fieldset>`:''}
 <fieldset><legend>${bot?'文件类型':'评论区媒体'}</legend>${chips('comments',d.comments)}</fieldset>
 <small>${bot?'仅采集选中的类型。':'留空表示不下载该部分。主帖与评论至少选一项。'}</small></div>
 <div class="pad stack"><div class="grid">
 ${field('本地目录','dir',d.dir,'maxlength="380"')}
 ${d.once?'':field('订阅名称（可选）','name',d.name,'maxlength="80" placeholder="自动使用来源名称"')}</div>
 <details ${edit&&(d.filter||d.start)?'open':''}><summary>更多设置</summary><div class="stack">
 ${!bot&&!post?field('主帖包含的标签或关键词','filter',d.filter,'placeholder="用空格分隔，需全部满足"'):''}
 <label class="field">遇到重复文件<select name="dup">${opts(duplicate,d.dup)}</select></label>
 ${d.once?'':`<div class="grid">${field('开始时间','start',d.start,'type="time"')+field('结束时间','end',d.end,'type="time"')}</div><small>北京时间，留空表示全天。结束早于开始表示跨午夜。</small>`}</div>
 </details></div></div>
 <section class="box pad sticky stack"><h3>${d.once?'本次下载':'订阅预览'}</h3><div id="summary" class="stack"></div>
 <div id="formError" role="alert" tabindex="-1" class="bad" hidden></div>
 <div class="actions">${d.once?btn('pick','预览并选文件','download','primary'):edit?btn('save','保存更改','tick','primary'):btn('enable','保存并启用','tick','primary')+btn('save','保存为暂停')}</div>
 <small>交互预览仅使用模拟数据，不会读取真实来源。</small></section></form>`
 updatePreview()
}
function collect(){
 const form=$('#editForm'),f=new FormData(form)
 for(const k of ['source','dir','name','filter','start','end','range','dup','from','to'])if(f.has(k))draft[k]=String(f.get(k)).trim()
 draft.main=f.getAll('main');draft.comments=f.getAll('comments')
}
const changedScope=()=>draft.id!==null&&['main','comments','range','filter'].some(k=>JSON.stringify(draft[k])!==JSON.stringify(byId(draft.id)[k]))
function sampleFiles(d){
 const bot=d.kind==='机器人'
 const words=(d.filter||'').trim().toLowerCase().split(/\s+/)
 const samples=bot?['示例合辑']:(d.kind==='指定主帖'?[d.source]:['雪山行记 #旅行','胶片日记 #摄影','徒步指南 #旅行'])
 return samples.flatMap((p,i)=>words.every(w=>p.toLowerCase().includes(w))?
 [[d.main,'附件'],[d.comments,bot?'文件':'评论']].flatMap(([arr,zone])=>arr.map(m=>p+' · '+zone+' '+(i+1)+'.'+['mp4','jpg','mp3','pdf','zip'][media.indexOf(m)])):[])
}
function updatePreview(){
 const d=draft,bot=d.kind==='机器人',post=d.kind==='指定主帖'
 const fresh=post&&d.range===postRanges[0]
 if(!bot){
  $('#mainPick').hidden=fresh
  if(fresh){document.querySelectorAll('[name=main]').forEach(e=>e.checked=false);d.main=[]}
 }
 $('#dates').hidden=d.range!=='指定日期'
 $('#rangeNote').textContent=bot?(d.range==='仅读当前页'?'不自动点击机器人的下一页。':'会向机器人发送翻页操作。可停止并保留已读结果。'):
 post?(fresh?'只跟踪启用后新增的评论，不下载主帖已有附件。':'始终限定这一条主帖及其评论。'):
 d.once?'按主帖发布时间筛选，含起止当天，使用北京时间。':
 d.range===modes[0]?'只处理启用后发布的主帖及其后续评论，不回扫旧帖。':'会补查选定范围内的旧帖，继续跟踪这些帖的新增评论。'
 const sample=d.source&&content(d)!=='尚未选择'?sampleFiles(d):[]
 const hasHistory=!d.once&&((!post&&d.range!==modes[0])||(post&&!fresh))
 $('#summary').innerHTML=facts([['来源',esc(d.source||'待选择')],['范围',d.range],['下载内容',bot?d.comments.join('、')||'待选择':content(d)],['重复文件',d.dup],['保存到',esc(d.dir||'待填写')],...(d.once?[]:[['时段',timeText(d)]])])+
 (!d.once&&d.source?`<details><summary>试匹配 · 示例命中 ${sample.length} 个文件</summary><p class="sub">仅演示筛选逻辑，不代表来源实际数量或下载承诺。</p>${sample.slice(0,4).map(file=>`<p class="break">${esc(file)}</p>`).join('')}</details>`:'')+
 (changedScope()?note('范围已改变。保存前需选择是否补扫，旧批次保持原参数。',true):
 d.id!==null?note('保留启用状态和扫描位置。新目录、去重策略只用于后续批次。'):
 hasHistory?note('启用后会下载匹配的已有内容，实际总量尚未统计。',true):'')
 $('#formError').hidden=true
 $('#inlineError')?.remove();document.querySelectorAll('[aria-invalid]').forEach(el=>{el.removeAttribute('aria-invalid');el.removeAttribute('aria-describedby')})
}
function formError(msg,k){
 const el=$('#formError');el.hidden=false;el.textContent=msg
 const f=k&&document.querySelector('[name="'+k+'"]')
 if(f){const box=f.closest('details');if(box)box.open=true;f.setAttribute('aria-invalid','true');f.setAttribute('aria-describedby','inlineError');f.insertAdjacentHTML('afterend',`<small role="alert" class="bad" id="inlineError">${esc(msg)}</small>`);el.hidden=true;f.focus();f.scrollIntoView({block:'center'})}else el.focus()
}
function submitForm(act){
 collect()
 updatePreview();const d=structuredClone(draft)
 if(!d.source)return formError('请选择或输入来源。','source')
 if(d.kind==='频道'&&/t\.me\/(?:c\/)?[^/]+\/\d+/.test(d.source))return formError('这是主帖链接。请选择「指定主帖」，避免扩大到整个频道。','source')
 if(d.kind==='指定主帖'&&!posts.some(p=>p.name===d.source)&&!/^https:\/\/t\.me\/(?:c\/)?[^/]+\/\d+/.test(d.source))return formError('请选择已收录的主帖，或输入完整的主帖链接。','source')
 if(d.range==='指定日期'&&((!d.from&&!d.to)||(d.from&&d.to&&d.from>d.to)))return formError('请选择有效日期范围。','from')
 if(!d.main.length&&!d.comments.length)return formError('至少选择一种要下载的媒体。')
 if(!/^(?:[a-z]:[\\/]|\\\\)/i.test(d.dir))return formError('请输入完整的本地保存路径。','dir')
 if((d.start||d.end)&&(!d.start||!d.end||d.start===d.end))return formError('请填写不同的开始、结束时间，或同时留空。','start')
 if(d.once){const files=sampleFiles(d);if(!files.length)return formError('示例未匹配文件，请检查关键词。','filter');return pickFiles(d,files)}
 const base=d.name||d.source.slice(0,80)
 d.name=base
 if(!draft.name&&subs.some(s=>s.id!==d.id&&s.name===base)){
  const suffix=' · '+content(d)
  const label=base.slice(0,74-suffix.length)+suffix
  d.name=label
  let n=2
  while(subs.some(s=>s.id!==d.id&&s.name===d.name))d.name=label+' '+n++
 }
 const prev=d.id===null?null:byId(d.id)
 const duplicateRule=subs.find(s=>s.id!==d.id&&['source','kind','main','comments','filter','range','dir','dup','start','end'].every(k=>JSON.stringify(s[k])===JSON.stringify(d[k])))
 function commit(extra=''){
  if(prev){Object.assign(prev,d,{event:extra||'已更新订阅，保留原进度',time:'15:20'});sid=prev.id}
  else{sid=subs.length;subs.unshift({...d,id:sid,on:act==='enable',ico:d.main.includes('图片')?'photo':'sub',color:'teal',time:'15:20',event:act==='enable'?'已启用，等待首次检查':'已保存，尚未启用',saved:0,skip:0,gb:'0',check:0})}
  go('sub');toast(prev?'订阅已更新':act==='enable'?'已启用新订阅':'已保存，当前不会下载')
 }
 if(duplicateRule)return modal('已有相同范围的订阅',note('请先查看「'+esc(duplicateRule.name)+'」，避免重复下载。',true),'查看已有订阅',()=>{sid=duplicateRule.id;go('sub')})
 if(!prev&&act==='enable'&&d.range===modes[2])return modal('确定补查全部历史？',facts([['来源',esc(d.source)],['下载内容',content(d)],['保存到',esc(d.dir)],['重复文件',d.dup]])+note('将从全部可读主帖中寻找匹配项，继续跟踪以后新增的内容。实际总量未知，可能占用大量磁盘空间和流量。',true),'确认启用并补查',()=>commit())
 if(prev&&changedScope()){
  const future=[modes[0],postRanges[0]].includes(d.range)
  return modal('应用新的筛选范围',note('已创建的批次和已保存的文件不变。')+`<label class="choice"><input type="radio" name="effect" checked>仅对之后的内容生效</label>${future?'':`<label class="choice"><input type="radio" name="effect" id="rescan">按新范围重新检查历史，保留去重记录</label>`}`,'确认更改',()=>commit($('#rescan')?.checked?'已安排补查历史':'已修改范围，仅处理后续内容'))
 }
 commit()
}
function queue(title,files,d){
 tasks.unshift({id:Math.max(0,...tasks.map(t=>t.id))+1,title,files,state:'排队中',count:files.length,done:0,ico:d.kind==='机器人'?'bot':'download',size:'等待开始',time:'15:20',dir:d.dir,dup:d.dup,from:d.kind==='机器人'?'机器人下载':'下载一次'})
 go('task');toast('已将 '+files.length+' 个文件加入模拟队列')
}
function pickFiles(d,files){
 modal('选择本次下载的文件',`<p>已读取 ${files.length} 个示例文件。只下载勾选项，继续读取不会自动扩大选择。</p>
 <label class="choice"><input type="checkbox" id="markAll" checked>全选当前 ${files.length} 项</label>
 <div>${files.map((file,i)=>`<label class="choice break"><input type="checkbox" name="pick" value="${i}" checked>${esc(file)}</label>`).join('')}</div>
 ${facts([['保存到',esc(d.dir)],['重复文件',d.dup]])}<div role="alert" class="bad" id="pickError"></div>`,'下载选中项（'+files.length+'）',()=>{
  const picks=[...panel.querySelectorAll('[name=pick]:checked')].map(el=>files[el.value])
  if(!picks.length){$('#pickError').textContent='请至少选择一个文件。';return false}
  queue(d.source,picks,d)
 })
}


const posts=examplePosts.slice(0,4).map((name,i)=>({name,channel:channels[i],tag:['旅行','摄影','音乐','设计'][i],n:[3,0,2,0][i],files:['已保存','未下载','文件缺失','未下载'].map((state,j)=>({state,name:name+' 0'+(j+1)+'.'+['mp4','jpg','mp3','pdf'][i]}))}))
function cover(i){
 const [sky,sun,hill,near]=[['#d7e9fb','#fff7de','#879fc2','#425e89'],['#f5e3cf','#fff5da','#d5a484','#825d5d'],['#d0e9ec','#f4f4db','#70afa9','#386873'],['#e5dff9','#f7f1ff','#b1a7d3','#645f90']][i%4]
 const city=i%2
 return `<svg aria-hidden="true" class="art" preserveAspectRatio="xMidYMid slice" viewBox="0 0 340 130">
 <path fill="${sky}" d="M0 0H340V130H0z"/><circle fill="${sun}" cx="${city?112:256}" cy="41" r="25"/>
 <path fill="${hill}" d="${city?'M0 103V46h26V20h17v34h22v24h39V55h24v11h35V40h22V15h9v30h24v21h53V30h33v22h40v90H0z':'M0 102 58 40l50 38 66-55 85 64 45-33 36 30v50H0z'}"/>
 <path fill="${near}" d="${city?'M0 68h33v14h22V53h24v46h34V78h22v21h36V67h20v30h28V49h41v48h27V78h23V60h30v80H0z':'M0 49l91 53 50-16 56 16 93-39 50 31v40H0z'}"/></svg>`
}
function library(body){
 const res=posts.filter(p=>matches(p.name,p.channel,'#'+p.tag))
 const tests={'全部':p=>true,'有新增':p=>p.n>0,'有文件缺失':p=>p.files.some(f=>f.state==='文件缺失')}
 tabs(Object.entries(tests).map(([k,f])=>[k,res.filter(f).length]))
 const rows=res.filter(tests[tab])
 body.innerHTML=rows.length?`<div class="library">${rows.map(p=>{
 const i=posts.indexOf(p)
 return `<section class="box"><div class="cover">${cover(i)}<span>${esc(p.channel)}</span></div><div class="pad">
 <div class="spread"><h3>${esc(p.name)}</h3>${p.n?status('新增 '+p.n,'active'):''}</div>
 <p class="spaced">#${p.tag} · 已收录 ${p.files.length} 项 · 已保存 ${p.files.filter(f=>f.state==='已保存').length} 项</p>
 <div class="spread spaced">${btn('post:'+i,'查看文件',artTypes[i%4])}${link('follow:'+i,'跟踪此帖')}</div></div></section>`
 }).join('')}</div>`:noMatch()
}
function openPost(p){
 const i=posts.indexOf(p)
 modal(p.name,`<div class="spread"><p>${esc(p.channel)} · #${p.tag}</p>${link('follow:'+i,'跟踪此帖')}</div>
 ${p.n?`<div class="spread">${status('有 '+p.n+' 项新增','active')}${link('seen:'+i,'标为已查看')}</div>`:''}
 ${p.files.map((f,j)=>`${j===0?'<h3>主帖附件</h3>':j===1?'<h3>评论区媒体</h3>':''}
 <div class="spread"><div class="grow"><strong class="break">${esc(f.name)}</strong><br>${status(f.state,{'已保存':'good','文件缺失':'warn','已排队':'active'}[f.state])}</div>${btn('file:'+i+':'+j,({'已保存':'查看位置','文件缺失':'补下载','已排队':'查看任务'})[f.state]||'下载')}</div>`).join('')}
 <p class="sub">标记只影响资源台。文件缺失指已确认原路径没有文件，磁盘离线时单独提示。</p>`)
}
function fileAction(i,j){
 const p=posts[i],f=p.files[j]
 if(f.state==='已保存'){modal('本地文件位置',facts([['位置',esc(f.path)],['状态','已保存在本机 · 示例'],['来源',esc(p.name)]]),'返回主帖',()=>openPost(p));return}
 if(f.state==='已排队'){go('task');query=f.name;render();return}
 const repair=f.state==='文件缺失'
 modal(repair?'补下载缺失文件':'下载文件',facts([['文件',esc(f.name)],['保存到',esc(prefs.dir)]])+note(repair?'仅这一个文件忽略历史记录，重新核对来源。遇到同名文件会另存。':'只下载当前文件，'+prefs.dup+'。'),'加入队列',()=>{
  f.state='已排队';queue(f.name,[f.name],{kind:'指定主帖',dir:prefs.dir,dup:repair?'仅本次补下载':prefs.dup})
 })
}
for(const p of posts)for(const f of p.files)f.path=prefs.dir+'\\'+p.channel+'\\'+f.name
function showImport(){
 modal('导入频道主帖',`<p>示例频道 · 旅行手记</p><p>已读取 3 条主帖，尚未读到末尾。这里只收录索引，不会下载文件。</p>
 <div>${['四季旅途','峡谷与湖泊','山路日出'].map((name,i)=>`<label class="choice"><input name="import" type="checkbox" value="${name}" ${posts.some(p=>p.name===name)?'disabled':i===0?'checked':''}>${name} ${posts.some(p=>p.name===name)?'· 已收录':''}</label>`).join('')}</div><div id="importError" role="alert"></div>`,'收录所选',()=>{
  const selection=[...panel.querySelectorAll('input:checked')]
  if(!selection.length){$('#importError').textContent='请勾选尚未收录的主帖。';return false}
  for(const {value} of selection)posts.push({name:value,channel:channels[4],tag:'旅行',n:1,files:[{name:value+'.jpg',state:'未下载'}]})
  go('library');toast('已收录 '+selection.length+' 条主帖')
 })
}
function settings(){
 root.innerHTML=header('设置','当前为离线原型。所有设置只在本次预览中有效。',btn('reset','还原示例数据','refresh'))+
 `<div class="layout editor"><div class="stack"><section class="box pad stack">
 <h3 class="sectionTitle">${icon('folder')}下载偏好</h3>
 ${field('默认目录','prefDir',prefs.dir)}
 <label class="field">重复文件<select id="prefDup">${opts(duplicate,prefs.dup)}</select><small>跳过已下载的文件时，资源库仍可单独补下载缺失项。</small></label>
 <label class="field">同时下载的文件数<select id="parallel">${opts([1,2,3,4],prefs.parallel)}</select><small>空出位置就开始下一项。手动下载优先，同一文件不会并行重复下载。</small></label>
 <p class="sub">目录和重复策略仅用于新建的任务与订阅。并发数从下一次分配开始生效。</p>
 <div class="actions">${btn('preferences','保存偏好','tick','primary')}</div></section>
 <section class="box pad stack"><h3>空间保护</h3>${facts([['缓存盘','C 盘 · 可用 32 GB'],['保存盘','D 盘 · 可用 '+(tasks.some(t=>t.state==='等待空间')?'3.4':'5.4')+' GB']])}
 <p>缓存和文件分别计算所需空间，空间不足时暂停领取受影响的文件。恢复后继续原批次。</p>${link('waiting','查看等待中的任务')}</section></div>
 <div class="stack"><section class="box pad stack"><div class="spread"><h3>林安 · 演示账号</h3>${status('已连接','good')}</div>
 <label class="field">连接方式<select id="proxy">${opts(['使用系统代理','直连','手动代理'],prefs.proxy)}</select></label>
 <div class="actions">${btn('probe','测试连接')+btn('apply','应用连接')}</div><p id="probe" role="status" class="sub">当前生效 · ${prefs.proxy}</p></section>
 <section class="box pad stack"><h3>缩略图缓存</h3><p id="cache">已用 ${prefs.cleared?'0':'128'} MB / 512 MB</p>${btn('cache','清理缩略图缓存')}</section>
 ${note('此处仅演示设置交互。没有真实登录、网络请求、磁盘操作或消息发送。')}</div></div>`
}
const actions={
 nav:k=>go(k),reset:()=>location.reload(),close:()=>panel.close(),
 confirm:()=>{const handler=modalHandler;if(handler&&handler()!==false&&handler===modalHandler&&panel.open)panel.close()},
 tab:k=>{tab=k;lists();[...$('#tabs').children].find(el=>el.getAttribute('aria-pressed')==='true')?.focus({preventScroll:true})},
 clear:()=>{query='';tab='全部';render()},
 select:k=>{sid=Number(k);lists();if(innerWidth<736){$('#detail').focus();$('#detail').scrollIntoView({block:'start'})}else $('button.entry.on')?.focus({preventScroll:true})},
 toggle:toggleSub, log:openLog,returnSub:backSub,
 checks:()=>modal('自动复查 · 70 条主帖',`<p>本次示例按最后一个未解决原因归类。其他主帖继续下载，这些不会计入「待我处理」。</p>${facts([['46 条','评论分页暂未读全'],['18 条','相册仍有成员待确认'],['6 条','暂时无法读取原主帖']])}${note('以上为示例原因，无法从截图推断真实分布。到期后分批复查，若确认需要你操作，将给出处理入口。')}`),
 scan:()=>{const s=byId(sid);s.time='15:20';s.event='已检查最新内容，暂未发现新增';lists();toast('模拟检查完成，原有复查安排保留')},
 act:k=>taskAction(getTask(k)),task:k=>taskDetails(getTask(k)),all:bulk,undoAll:bulk,
 show:k=>{sid=Number(k);go('sub')},
 del:k=>modal('移除已暂停的任务？',note('只移除这条未完成的任务。已保存的文件保留，未完成部分将不能继续。',true),'确认移除',()=>{
  const t=getTask(k);tasks=tasks.filter(x=>x!==t);batch=batch.filter(x=>x.t!==t)
  posts.flatMap(p=>p.files).filter(f=>f.name===t.title).forEach(f=>f.state=t.dup==='仅本次补下载'?'文件缺失':'未下载')
  query='';tab='全部';refreshTasks('任务已移除，已保存文件保留')
 }),
 new:()=>startForm(),once:()=>startForm(true),edit:()=>startForm(false,byId(sid)),backForm,
 kind:k=>{if(draft.kind===k)return;collect();const old=draft.kind;draft[old]={source:draft.source,range:draft.range,filter:draft.filter,main:draft.main,comments:draft.comments}
 Object.assign(draft,{kind:k},draft[k]||{source:'',range:'',filter:'',main:[],comments:['视频']});editor();if(draft.dirty)$('#editForm').dataset.dirty='1'},
 sample:k=>{$('[name=source]').value=k;$('#editForm').dataset.dirty='1';draft.dirty=true;collect();updatePreview()},
 save:()=>submitForm('save'),enable:()=>submitForm('enable'),pick:()=>submitForm('pick'),
 import:showImport,post:k=>openPost(posts[k]),seen:k=>{posts[k].n=0;lists();openPost(posts[k])},
 follow:k=>startForm(false,null,posts[k]),file:fileAction,
 preferences:()=>{const dir=$('[name=prefDir]').value.trim();if(!/^(?:[a-z]:[\\/]|\\\\)/i.test(dir))return toast('请输入完整的目录路径')
 Object.assign(prefs,{dir,dup:$('#prefDup').value,parallel:Number($('#parallel').value)});toast('已保存，新建任务将使用此偏好')},
 waiting:()=>{go('task');tab='等待中';lists()},
 probe:()=>$('#probe').textContent='模拟测试通过 · '+$('#proxy').value+'。当前生效 · '+prefs.proxy,
 apply:()=>{prefs.proxy=$('#proxy').value;$('#probe').textContent='已应用 · '+prefs.proxy+'（模拟）'},
 cache:()=>modal('清理已保存的缩略图？',note('只清理资源台的缩略图，不会删除下载文件和任务。'),'清理缓存',()=>{
  prefs.cleared=true;$('#cache').textContent='已用 0 MB / 512 MB';toast('模拟清理完成')
 })
}
document.addEventListener('click',e=>{
 const el=e.target.closest('[data-act]')
 if(!el)return
 const [k,...args]=el.dataset.act.split(':')
 const run=()=>actions[k](...args)
 if(page==='editor'&&['nav','once','backForm'].includes(k)&&$('#editForm').dataset.dirty){
  modal('放弃未保存的更改？',note('返回后本次填写的内容将丢失。'),'放弃更改',run);return
 }
 run()
})
document.addEventListener('input',e=>{
 if(e.target.id==='search'){query=e.target.value;lists()}
 if(e.target.closest('#editForm')){
  draft.dirty=true
  $('#editForm').dataset.dirty='1';collect()
  if(e.target.name==='source'&&draft.kind==='频道'&&/^https:\/\/t\.me\/(?:c\/)?[^/]+\/\d+(?:[?#].*)?$/.test(draft.source)){
   const url=draft.source
   draft.source='';$('[name=source]').value=''
   actions.kind('指定主帖');$('[name=source]').value=url;collect()
   $('#editForm').dataset.dirty='1';$('[name=source]').focus()
   toast('已识别为指定主帖，仅处理这条帖子。')
  }
  updatePreview()
 }
})
document.addEventListener('change',e=>{
 if(e.target.id==='markAll')panel.querySelectorAll('[name=pick]').forEach(el=>el.checked=e.target.checked)
 if(e.target.name==='pick'){$('#markAll').checked=!panel.querySelector('[name=pick]:not(:checked)');$('#markAll').indeterminate=!$('#markAll').checked&&!!panel.querySelector('[name=pick]:checked')}
 if(e.target.name==='pick'||e.target.id==='markAll'){
  $('#pickError').textContent=''
  panel.querySelector('[data-act=confirm]').textContent='下载选中项（'+panel.querySelectorAll('[name=pick]:checked').length+'）'
 }
})
document.addEventListener('submit',e=>e.preventDefault())
render()
