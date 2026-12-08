/* Add at the end of the live revision. Configuration lives here, not on the VPS. */
(function () {
 var cfg={id:'rust_recovery_1x',ip:'92.5.239.174',port:7796,name:'[GLOBAL] SURVIVAL 10X',capacity:80};
 handlers.GetRecoveryServerConfig=function(){return {id:cfg.id,port:cfg.port,name:cfg.name,capacity:cfg.capacity};};
 var prior=handlers.GetServersList;
 if(prior && prior.rvGlobal2026Base!==undefined)prior=prior.rvGlobal2026Base;
 handlers.GetServersList=function(args,context){
  var result;
  try {result=typeof prior==='function'?prior(args,context):{servers:[]};}catch(e){result={servers:[]};}
  if(!result||!Array.isArray(result.servers))result={servers:[]};
  var now=Math.floor(Date.now()/1000),d=null,last=0,count=0,statKey='server_stats_'+cfg.id,presKey='revoked_presence_'+cfg.id,histKey='revoked_last_'+cfg.id;
  try {var td=server.GetTitleData({Keys:[statKey]}).Data||{};d=JSON.parse(td[statKey]||'null');}catch(e){}
  var fresh=!!(d&&d.server_id===cfg.id&&Number(d.port)===cfg.port&&d.online===true&&typeof d.updated_at==='number'&&isFinite(d.updated_at)&&d.updated_at<=now+10&&now-d.updated_at<=90&&typeof d.players==='number'&&isFinite(d.players)&&Math.floor(d.players)===d.players&&d.players>=0&&d.players<=512);
  var me=typeof currentPlayerId==='string'?currentPlayerId:'';
  if(/^[A-Za-z0-9_-]{1,64}$/.test(me)){
   try {var h=server.GetUserReadOnlyData({PlayFabId:me,Keys:[histKey]}).Data||{};var v=Number((h[histKey]||{}).Value);if(isFinite(v)&&v>0&&v<=now)last=Math.floor(v);}catch(e){}
   if(fresh)try{
    var friends=(server.GetFriendsList({PlayFabId:me}).Friends||[]).slice(0,100),keys=friends.filter(function(f){return typeof f.FriendPlayFabId==='string'&&/^[A-Za-z0-9_-]{1,64}$/.test(f.FriendPlayFabId);}).map(function(f){return 'rv_ok_'+f.FriendPlayFabId;});
    if(keys.length){var proof=server.GetUserInternalData({PlayFabId:me,Keys:keys}).Data||{},accepted=Object.create(null),seen=Object.create(null);keys.forEach(function(k){if(proof[k]&&proof[k].Value==='1')accepted[k.slice(6)]=true;});var pd=server.GetTitleInternalData({Keys:[presKey]}).Data||{},p=JSON.parse(pd[presKey]||'null');if(p&&typeof p.updated_at==='number'&&isFinite(p.updated_at)&&p.updated_at<=now+10&&now-p.updated_at<=90&&Array.isArray(p.accounts))p.accounts.slice(0,512).forEach(function(a){if(typeof a==='string'&&accepted[a]&&!seen[a]){seen[a]=true;count++;}});}
   }catch(e){count=0;}
  }
  // Remove the obsolete entry even if an earlier wrapper created it. No ADM filtering here.
  result.servers=result.servers.filter(function(s){return s&&s.id!==cfg.id&&!(s.ip===cfg.ip&&Number(s.port)===cfg.port);});
  result.servers.push({id:cfg.id,ip:cfg.ip,port:cfg.port,name:cfg.name,players:fresh?d.players:0,capacity:cfg.capacity,online:fresh,status:fresh?'online':'offline',ping:-1,ping_available:false,prime:0,favourite:false,last_played:last,friends:count});
  return result;
 };
 handlers.GetServersList.rvGlobal2026Base=prior||null;
})();
