# Аддон на Lua 5.1 с имитацией интерфейса игры: uv run --no-project --with lupa python tests/addon_test.py
import sys, os
from lupa import lua51
A=os.path.join(os.path.dirname(os.path.abspath(__file__)),'..','addon','KikitaWoWVoiceInput')
lua=lua51.LuaRuntime(encoding=None)
lua.execute(rb'''
sent={} errors={} binds={} focus=nil now=1700000000 reloaded=false combat=false said={}
strtrim=function(s) return (s:gsub('^%s+',''):gsub('%s+$','')) end ScrollingEdit_OnTextChanged=function() end strlower=string.lower tinsert=table.insert
local M={}
function M:SetAutoFocus() end
local function nop() end
local meta={__index=function(t,k) if M[k] then return M[k] end if type(k)=="string" and k:match("^%u") then return nop end end}
function mk(kind,name) local o=setmetatable({_k=kind,_n=name,_t="",_s={},_a={},_shown=true},meta) if name then _G[name]=o end return o end
function CreateFrame(kind,name) local o=mk(kind,name) frames[#frames+1]=o return o end
frames={}
function M:SetScript(k,f) self._s[k]=f end
function M:GetText() return self._t end
function M:SetText(t) self._t=t end
function M:GetName() return self._n end
function M:SetFocus() focus=self end
function M:ClearFocus() if focus==self then focus=nil end end
function M:Show() self._shown=true end
function M:Hide() self._shown=false if self._s.OnHide then self._s.OnHide(self) end end
function M:IsShown() return self._shown end
function M:GetAttribute(k) return self._a[k] end
function M:CreateFontString() return mk("FS") end
function M:SetChecked(v) self._c=v end
function M:GetChecked() return self._c end
function M:Enable() self._e=true end
function M:Disable() self._e=false end
function M:GetFrameLevel() return 1 end
function M:AddMessage(t) said[#said+1]=t end
function GetCurrentKeyBoardFocus() return focus end
function InCombatLockdown() return combat end
function SetOverrideBindingClick(o,p,k,b) binds[k]=b end
function SendChatMessage(t,k,l,to) sent[#sent+1]={t,k,to} end
function GetNumPartyMembers() return party or 0 end
function GetNumRaidMembers() return 0 end
function IsInGuild() return true end
function ReloadUI() reloaded=true end
function time() return now end
function IsAltKeyDown() return alt end function IsControlKeyDown() return ctrl end function IsShiftKeyDown() return false end
UIParent=mk("F","UIParent") UIErrorsFrame=mk("F") InterfaceOptionsFrame=mk("F") UISpecialFrames={} SlashCmdList={}
function InterfaceOptions_AddCategory(p) cat=p end
chat=mk("EditBox","ChatFrame1EditBox") chat._a={chatType="SAY",stickyType="PARTY"} DEFAULT_CHAT_FRAME=mk("F") DEFAULT_CHAT_FRAME.editBox=chat
mail=mk("EditBox","SendMailNameEditBox")
function ChatEdit_ChooseBoxForSend() return chat end
function ChatEdit_ActivateChat(b) focus=b end
function ChatEdit_OnEscapePressed(b) b._t="" if focus==b then focus=nil end end
function tick(dt) for _,f in ipairs(frames) do if f._s.OnUpdate then f._s.OnUpdate(f,dt or 0.02) end end end
function event(e,a) for _,f in ipairs(frames) do if f._s.OnEvent then f._s.OnEvent(f,e,a) end end end
function typ(s) if focus then focus._t=focus._t..s end end
''')
ex=lambda s: lua.execute(s.encode() if isinstance(s,str) else s)
ev=lambda s: lua.eval(s.encode())
def load(state=b''):
    ex(state)
    for f in ('Core.lua','Settings.lua'): ex(open(A+'/'+f,'rb').read())
    ev('event("ADDON_LOADED","KikitaWoWVoice")'); ev('event("PLAYER_LOGIN")')
def frame(k,t):
    b=bytes([k])+t.encode(); s=0
    for i,x in enumerate(b): s=(s+x*(i+1))%65521
    b+=s.to_bytes(2,'big'); return 'Y'+''.join(chr(65+(x>>4))+chr(65+(x&15)) for x in b)+'Z'
def press():
    if ev('focus')is None: ex('KikitaWoWVoiceTrigger._s.OnClick()')
def dictate(k,t,noise=''):
    press(); ex('typ("#KV#")'); ex('tick()'); f=frame(k,t)
    for i in range(0,len(f),64): ex('typ("%s")'%(f[i:i+64]+noise)); ex('tick()')
    ex('tick()')
def flush():
    for _ in range(40): ex('tick(0.5)')
    r=[tuple(None if v is None else v.decode() for v in (x[1],x[2],x[3])) for x in ev('sent').values()]; ex('sent={}'); return r
def ok(name,c,info=''):
    print('ok  ' if c else 'FAIL',name,info if not c else ''); 
    if not c: sys.exit(1)
state='KikitaWoWVoice_State={written=1700000000,stamp=5,key="ALT-CTRL-V",mic="",lang="ru",autoSend=true,sounds=true,mics={{id="{a}",name="Мик 1"},{id="{b}",name="Мик 2"}}}'
load(state.encode())
ok('биндинг',ev('binds["ALT-CTRL-SHIFT-F11"]')==b'KikitaWoWVoiceTrigger')
T='Привет, ёж! Hello 😀'
dictate(1,T); r=flush(); ok('закрытый чат, группы нет -> SAY',r==[(T,'SAY',None)],r); ok('фокус отпущен',ev('focus') is None)
ex('party=2'); dictate(1,T,'wwц1 '); r=flush(); ok('шум от зажатых клавиш, PARTY',r==[(T,'PARTY',None)],r)
ex('focus=chat chat._t="набрано" chat._a.chatType="WHISPER" chat._a.tellTarget="Вася"'); dictate(1,'и сказано'); r=flush()
ok('открытый чат дополняется',r==[('набрано и сказано','WHISPER','Вася')],r); ok('чат закрыт',ev('focus') is None and ev('chat._t')==b'')
ex('focus=mail mail._t="Кому"'); dictate(1,'Петя'); r=flush(); ok('чужое поле: вставка без отправки',r==[] and ev('mail._t').decode()=='Кому Петя' and ev('focus==mail'),(r,ev('mail._t').decode()))
ex('focus=nil'); dictate(2,T); r=flush(); ok('режим без отправки',r==[] and ev('chat._t').decode()==T and ev('focus==chat')); ex('focus=nil chat._t=""')
long=' '.join(['длинноеслово%d'%i for i in range(60)]); dictate(1,long); r=flush()
ok('длинный текст',len(r)>1 and all(len(x[0].encode())<=250 for x in r) and ' '.join(x[0] for x in r)==long,r)
dictate(1,'щ'*300); r=flush(); ok('без пробелов',''.join(x[0] for x in r)=='щ'*300)
press(); ex('typ("YABABABAZ")'); ex('tick()'); ok('битый кадр не уходит',flush()==[] and ev('focus') is None)
press(); [ex('tick(0.5)') for _ in range(8)]; ok('тайм-аут отпускает клавиатуру',ev('focus') is None)
dictate(3,'Микрофон молчит'); ok('уведомление',flush()==[] )
# окно
ex('SlashCmdList.KIKITAWOWVOICE()'); W='KikitaWoWVoiceWindow'
ok('окно и микрофоны',ev(W+'._shown') and ev('#'+W+'.mics')==3)
ok('применить выключено',not ev(W+'.apply._e'))
ex(f'local w={W} w.keyButton._s.OnClick() alt=true w._s.OnKeyDown(w,"LALT") w._s.OnKeyDown(w,"G")')
ok('захват клавиши',ev(W+'.keyButton._t')==b'Alt+G' and ev(W+'.apply._e'),ev(W+'.keyButton._t'))
ex(f'alt=nil local w={W} w.keyButton._s.OnClick() w.capture._s.OnClick(w.capture,"Button4")'); ok('кнопка мыши',ev(W+'.keyButton._t').decode()=='Мышь 4')
ex(f'local b={W}.words b._t="рдд,\\nгалдишоны " b._s.OnTextChanged(b)')
ex(f'local r={W}.mics[2] r._s.OnClick(r) {W}.apply._s.OnClick()')
ok('сохранено',ev('reloaded') and ev('KikitaWoWVoiceDB.key')==b'BUTTON4' and ev('KikitaWoWVoiceDB.mic')==b'{a}' and ev('KikitaWoWVoiceDB.stamp')==1700000000)
ok('слова сохранены',ev('KikitaWoWVoiceDB.words').decode()=='рдд, галдишоны',ev('KikitaWoWVoiceDB.words').decode())
ex('frames={} said={}'); load(); ok('после перезагрузки новое',b'\xd0\x9c\xd1\x8b\xd1\x88\xd1\x8c 4' in ev('said[1]'))
ex('frames={} said={} now=1700009999'); load(); ok('программа не запущена',b'FF5555' in ev('said[1]'))
before=ev('KikitaWoWVoiceDB.words')
ex('api_export=KikitaWoWVoice.ExportSettings()')
ok('API export excludes microphone',ev('api_export.mic') is None)
ok('API registration',ev('KikitaAddonsRegistry["voice-input"].settingsVersion')==1)
ex('api_plan,api_error=KikitaWoWVoice.PrepareImport({key="F9",words="imported",autoSend=false},1)')
ok('API prepare without mutation',ev('api_plan~=nil') and ev('KikitaWoWVoiceDB.words')==before)
ex('api_plan.apply()')
ok('API import',ev('KikitaWoWVoiceDB.key')==b'F9' and ev('KikitaWoWVoiceDB.autoSend')==False and ev('KikitaWoWVoiceDB.words')==b'imported')
ex('api_plan.rollback()')
ok('API rollback',ev('KikitaWoWVoiceDB.words')==before)
ex('bad_plan=KikitaWoWVoice.PrepareImport({key="F9"},2)')
ok('API future schema rejected',ev('bad_plan') is None)
ex('bad_plan=KikitaWoWVoice.PrepareImport({autoSend="yes"},1)')
ok('API invalid type rejected',ev('bad_plan') is None)
print('ALL VOICE TESTS PASSED')
