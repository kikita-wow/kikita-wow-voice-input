const fs=require('fs'),path=require('path');
const {lua,lauxlib,lualib,to_luastring}=require('fengari');
const ui=path.resolve(__dirname,'../../kikita-wow-ui');
const addon=path.resolve(__dirname,'../addon/KikitaWoWVoiceInput');
for(const theme of ['native-fallback','blizzard','dark','light']) {
 const L=lauxlib.luaL_newstate();lualib.luaL_openlibs(L);
 const run=s=>{if(lauxlib.luaL_dostring(L,to_luastring(s))!==lua.LUA_OK)throw Error(theme+': '+lua.lua_tojsstring(L,-1));};
 run(fs.readFileSync(path.join(ui,'tests/mock.lua'),'utf8'));
 run(`
 function time() return 1000 end
 function GetBindingAction() return '' end
 function GetChannelList() return 1,'General',2,'Trade' end
 function GetChannelName(name) if name==1 or name=='General' then return 1,'General' else return 2,'Trade' end end
 function GetNumPartyMembers() return 1 end
 function GetNumRaidMembers() return 0 end
 function IsInGuild() return true end
 function GetBattlefieldStatus() return 'none' end
 function InterfaceOptions_AddCategory() end
 function UIDropDownMenu_Initialize(f,fn) f.initialize=fn end
 function UIDropDownMenu_SetWidth() end
 function UIDropDownMenu_SetText(f,t) f.text=t end
 function UIDropDownMenu_CreateInfo() return {} end
 function UIDropDownMenu_AddButton() end
 InterfaceOptionsFrame=CreateFrame('Frame')
 KikitaWoWVoice_State={stamp=1,written=1000,key='F8',mic='',lang='ru',words='',autoSend=true,sounds=true}
 `);
 if(theme==='native-fallback')run(fs.readFileSync(path.join(addon,'Lib/UI.lua'),'utf8'));
 else {
  const modules=['Core','Drawing','Buttons','Inputs','Selection','Dropdown','API'];
  for(const name of modules)run(fs.readFileSync(path.join(ui,'KikitaWoWUI',name+'.lua'),'utf8'));
  run('KikitaUI.State.theme='+JSON.stringify(theme));
 }
 // Files in TOC order with the addon's private table; the UI copy is chosen above.
 run('NS={}');
 for(const line of fs.readFileSync(path.join(addon,'KikitaWoWVoiceInput.toc'),'utf8').split(/\r?\n/)) {
  if(!/\.lua$/.test(line)||line==='State.lua'||/^Lib\\(UI|Json|SettingsIO|TransferUI)\.lua$/.test(line))continue;
  lua.lua_pushstring(L,to_luastring(fs.readFileSync(path.join(addon,...line.split('\\')),'utf8')));lua.lua_setglobal(L,to_luastring('SOURCE'));
  run("assert((loadstring or load)(SOURCE))('KikitaWoWVoiceInput',NS)");
 }
 run(`
 KikitaWoWVoice.LoadSettings()
 KikitaWoWVoice.OpenSettings()
 assert(KikitaWoWVoiceWindow:IsShown())
 local before=frameCount
 KikitaWoWVoice.OpenSettings()
 assert(before==frameCount)
 KikitaWoWVoiceWindow:Hide()
 KikitaWoWVoice.OpenSettings()
 assert(before==frameCount)
 `);
}
console.log('Voice settings use real UI in native fallback and all three themes, without frame recreation');
