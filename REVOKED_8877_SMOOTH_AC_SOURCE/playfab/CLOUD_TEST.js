/* Original SOLO friend handlers; append only if absent in live CloudScript. */
/* Native client handler names recovered from IL2CPP string literals.
 * Pending requests and consent markers are server-only (never trusted from client tags).
 * Game UI compatibility requires a live client test. */
function rvFriendTarget(args) {
    var me=typeof currentPlayerId==='string'?currentPlayerId:'';
    var peer=args && args.friendId;
    if (!/^[A-Za-z0-9_-]{1,64}$/.test(me) || typeof peer!=='string' ||
        !/^[A-Za-z0-9_-]{1,64}$/.test(peer) || me===peer) throw Error('invalid_friend');
    return {me:me,peer:peer};
}
function rvFriendData(id,key) {
    var row=(server.GetUserInternalData({PlayFabId:id,Keys:[key]}).Data||{})[key];
    return row?row.Value:null;
}
function rvFriendWrite(id,key,value) {
    var data={};data[key]=String(value);
    server.UpdateUserInternalData({PlayFabId:id,Data:data});
}
function rvFriendRemoveData(id,key) {
    server.UpdateUserInternalData({PlayFabId:id,KeysToRemove:[key]});
}
function rvFriendEntry(id,peer) {
    var list=server.GetFriendsList({PlayFabId:id}).Friends||[];
    for(var i=0;i<list.length;i++) if(list[i].FriendPlayFabId===peer)return list[i];
    return null;
}
function rvFriendAdd(id,peer,tags) {
    if(!rvFriendEntry(id,peer))server.AddFriend({PlayFabId:id,FriendPlayFabId:peer});
    server.SetFriendTags({PlayFabId:id,FriendPlayFabId:peer,Tags:tags});
}
function rvFriendDelete(id,peer) {
    if(rvFriendEntry(id,peer))server.RemoveFriend({PlayFabId:id,FriendPlayFabId:peer});
}
handlers.SendFriendRequest=function(args,context) {
    var p=rvFriendTarget(args),key='rv_req_'+p.me,now=Math.floor(Date.now()/1000);
    if(rvFriendData(p.peer,'rv_ok_'+p.me)==='1') return {success:true,status:'accepted'};
    var old=Number(rvFriendData(p.peer,key));
    if(old>0 && now-old<604800 && rvFriendEntry(p.peer,p.me))return {success:true,status:'pending'};
    // Do not overwrite an unrelated existing native friend relationship.
    var entry=rvFriendEntry(p.peer,p.me);
    if(entry && (!entry.Tags || entry.Tags.indexOf('request')<0))return {success:false,status:'already_exists'};
    rvFriendWrite(p.peer,key,now);
    rvFriendAdd(p.peer,p.me,['request','new']);
    return {success:true,status:'pending'};
};
handlers.AcceptFriendRequest=function(args,context) {
    var p=rvFriendTarget(args),key='rv_req_'+p.peer,now=Math.floor(Date.now()/1000);
    var stamp=Number(rvFriendData(p.me,key));
    if(!(stamp>0 && stamp<=now && now-stamp<604800))return {success:false,status:'no_request'};
    if(!rvFriendEntry(p.me,p.peer))return {success:false,status:'no_request'};
    rvFriendAdd(p.me,p.peer,[]);
    rvFriendAdd(p.peer,p.me,[]);
    rvFriendWrite(p.me,'rv_ok_'+p.peer,'1');
    rvFriendWrite(p.peer,'rv_ok_'+p.me,'1');
    rvFriendRemoveData(p.me,key);
    return {success:true,status:'accepted'};
};
handlers.DenyFriendRequest=function(args,context) {
    var p=rvFriendTarget(args),incoming='rv_req_'+p.peer,outgoing='rv_req_'+p.me;
    var accepted=rvFriendData(p.me,'rv_ok_'+p.peer)==='1';
    var hasIncoming=!!rvFriendData(p.me,incoming),hasOutgoing=!!rvFriendData(p.peer,outgoing);
    // Never delete arbitrary relationships on a third-party account.
    if(accepted){
        rvFriendRemoveData(p.me,'rv_ok_'+p.peer);rvFriendRemoveData(p.peer,'rv_ok_'+p.me);
        rvFriendDelete(p.me,p.peer);rvFriendDelete(p.peer,p.me);
    }else if(hasIncoming){rvFriendDelete(p.me,p.peer);}
    else if(hasOutgoing){rvFriendDelete(p.peer,p.me);}
    if(hasIncoming)rvFriendRemoveData(p.me,incoming);
    if(hasOutgoing)rvFriendRemoveData(p.peer,outgoing);
    return {success:true,status:'removed'};
};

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

(function(){
 var prior=handlers.GetServersList;
 handlers.GetServersList=function(args,context){
  var v=(server.GetTitleData({Keys:['avisTunnel']}).Data||{}).avisTunnel;
  if(!v)return prior(args,context);
  var p=v.trim().split(':');
  return {servers:[{id:'avis_test',ip:p[0],port:Number(p[1]),name:'[TEST] AVIS',players:0,capacity:80,online:true,status:'online',ping:-1,ping_available:false,prime:0,favourite:false,last_played:0,friends:0}]};
 };
})();
