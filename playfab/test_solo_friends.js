const assert=require('assert'),vm=require('vm'),fs=require('fs');
const rows=new Map(),links=new Map();
function data(id){if(!rows.has(id))rows.set(id,{});return rows.get(id);}
function friends(id){if(!links.has(id))links.set(id,new Map());return links.get(id);}
const ctx={handlers:{},currentPlayerId:'A',server:{
 GetUserInternalData:({PlayFabId,Keys})=>({Data:Object.fromEntries(Keys.filter(k=>Object.hasOwn(data(PlayFabId),k)).map(k=>[k,{Value:data(PlayFabId)[k]}]))}),
 UpdateUserInternalData:({PlayFabId,Data,KeysToRemove})=>{Object.assign(data(PlayFabId),Data||{});for(const k of KeysToRemove||[])delete data(PlayFabId)[k];},
 GetFriendsList:({PlayFabId})=>({Friends:[...friends(PlayFabId)].map(([FriendPlayFabId,Tags])=>({FriendPlayFabId,Tags}))}),
 AddFriend:({PlayFabId,FriendPlayFabId})=>friends(PlayFabId).set(FriendPlayFabId,[]),
 SetFriendTags:({PlayFabId,FriendPlayFabId,Tags})=>friends(PlayFabId).set(FriendPlayFabId,Tags),
 RemoveFriend:({PlayFabId,FriendPlayFabId})=>friends(PlayFabId).delete(FriendPlayFabId)
}};
vm.runInNewContext(fs.readFileSync(__dirname+'/append_solo_friends.js','utf8'),ctx);
const call=(me,handler,peer)=>{ctx.currentPlayerId=me;return ctx.handlers[handler]({friendId:peer,PlayFabId:'OTHER'});};
assert.throws(()=>call('A','SendFriendRequest','A'));
assert.equal(call('B','AcceptFriendRequest','A').status,'no_request');
assert.equal(call('A','SendFriendRequest','B').status,'pending');
assert.equal(call('A','SendFriendRequest','B').status,'pending');
assert.equal(call('B','AcceptFriendRequest','A').status,'accepted');
assert.equal(data('A').rv_ok_B,'1');assert.equal(data('B').rv_ok_A,'1');
assert.equal(call('A','DenyFriendRequest','B').status,'removed');assert.equal(friends('A').size,0);assert.equal(friends('B').size,0);
assert.equal(call('A','SendFriendRequest','B').status,'pending');assert.equal(call('A','DenyFriendRequest','B').status,'removed');assert.equal(friends('B').size,0);assert.equal(data('B').rv_req_A,undefined);
console.log('SOLO friend handlers PASS');
