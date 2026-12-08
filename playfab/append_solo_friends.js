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
