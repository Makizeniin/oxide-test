/* Append after existing GetServersList in the live revision. Separate recovery ID and port. */
(function(){
 var original=handlers.GetServersList;
 if(typeof original!=='function')throw Error('GetServersList missing');
 handlers.GetServersList=function(args,context){
  var result=original(args,context),id='rust_recovery_1x',port=7796,ip='92.5.239.174';
  if(!result||!Array.isArray(result.servers)||result.servers.some(function(s){return s.id===id||(s.ip===ip&&Number(s.port)===port);}))return result;
  var now=Math.floor(Date.now()/1000),d=null,last=0,count=0;
  try{var td=server.GetTitleData({Keys:['server_stats_'+id]}).Data||{};d=JSON.parse(td['server_stats_'+id]||'null');}catch(e){}
  var fresh=!!(d&&d.server_id===id&&d.port===port&&d.online===true&&typeof d.updated_at==='number'&&isFinite(d.updated_at)&&d.updated_at<=now+10&&now-d.updated_at<=90&&d.capacity===8&&typeof d.players==='number'&&isFinite(d.players)&&Math.floor(d.players)===d.players&&d.players>=0&&d.players<=8);
  var me=typeof currentPlayerId==='string'?currentPlayerId:'';
  if(me&&/^[A-Za-z0-9_-]{1,64}$/.test(me)){
   try{var h=server.GetUserReadOnlyData({PlayFabId:me,Keys:['revoked_last_'+id]}).Data||{};var v=Number((h['revoked_last_'+id]||{}).Value);if(isFinite(v)&&v>0&&v<=now)last=Math.floor(v);}catch(e){}
   if(fresh)try{
    var friends=(server.GetFriendsList({PlayFabId:me}).Friends||[]).slice(0,100),keys=friends.filter(function(f){return typeof f.FriendPlayFabId==='string'&&/^[A-Za-z0-9_-]{1,64}$/.test(f.FriendPlayFabId);}).map(function(f){return 'rv_ok_'+f.FriendPlayFabId;});
    if(keys.length){var proof=server.GetUserInternalData({PlayFabId:me,Keys:keys}).Data||{},accepted=Object.create(null),seen=Object.create(null);keys.forEach(function(k){if(proof[k]&&proof[k].Value==='1')accepted[k.slice(6)]=true;});var pd=server.GetTitleInternalData({Keys:['revoked_presence_'+id]}).Data||{},p=JSON.parse(pd['revoked_presence_'+id]||'null');if(p&&typeof p.updated_at==='number'&&isFinite(p.updated_at)&&p.updated_at<=now+10&&now-p.updated_at<=90&&Array.isArray(p.accounts))p.accounts.slice(0,512).forEach(function(a){if(typeof a==='string'&&accepted[a]&&!seen[a]){seen[a]=true;count++;}});}
   }catch(e){count=0;}
  }
  result.servers.push({id:id,ip:ip,port:port,name:d&&typeof d.name==='string'&&d.name.length<=128&&d.name.trim()?d.name:'[RECOVERY] REVOKED RUST 1X',players:fresh?d.players:0,capacity:8,online:fresh,status:fresh?'online':'offline',ping:-1,ping_available:false,prime:0,favourite:false,last_played:last,friends:count});return result;
 };
})();
