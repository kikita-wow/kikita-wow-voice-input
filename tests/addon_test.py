# Lua 5.1: uv run --no-project --with lupa python tests/addon_test.py
from pathlib import Path
from lupa import lua51

root = Path(__file__).resolve().parents[1] / "addon" / "KikitaWoWVoiceInput"
lua = lua51.LuaRuntime(encoding=None)
lua.execute(r'''
sent, frames, binds, said = {}, {}, {}, {}
focus, now, combat = nil, 1700000000, false
local methods = {}
local meta = {__index=function(_, k)
    if methods[k] then return methods[k] end
    if type(k) == "string" and k:match("^%u") then return function() end end
end}
function CreateFrame(kind, name, parent)
    local f=setmetatable({kind=kind, name=name, parent=parent, scripts={}, attrs={}, shown=true, text=""}, meta)
    frames[#frames+1]=f
    if name then _G[name]=f end
    return f
end
function methods:SetScript(k,v) self.scripts[k]=v end
function methods:HookScript(k,v) self.scripts[k]=v end
function methods:SetText(v) self.text=v or "" end
function methods:GetText() return self.text end
function methods:GetName() return self.name end
function methods:Show() self.shown=true end
function methods:Hide() self.shown=false; if self.scripts.OnHide then self.scripts.OnHide(self) end end
function methods:IsShown() return self.shown end
function methods:SetFocus() focus=self end
function methods:ClearFocus() if focus==self then focus=nil end end
function methods:GetAttribute(k) return self.attrs[k] end
function methods:SetAttribute(k,v) self.attrs[k]=v end
function methods:Enable() self.enabled=true end
function methods:Disable() self.enabled=false end
function methods:SetValue(v) self.value=v end
function methods:SetItems(v) self.items=v end
function methods:SetChecked(v) self.checked=v end
function methods:Raise() end
function methods:AddMessage(v) said[#said+1]=v end
function methods:CreateFontString() return CreateFrame("FontString") end
function methods:SetPoint() end
UIParent=CreateFrame("Frame","UIParent")
DEFAULT_CHAT_FRAME=CreateFrame("Frame")
UIErrorsFrame=CreateFrame("Frame")
InterfaceOptionsFrame=CreateFrame("Frame")
UISpecialFrames, SlashCmdList = {}, {}
function InterfaceOptions_AddCategory() end
function GetCurrentKeyBoardFocus() return focus end
function InCombatLockdown() return combat end
function SetOverrideBindingClick(_,_,k,b) binds[k]=b end
function SendChatMessage(t,k,l,target) sent[#sent+1]={t,k,target} end
function GetNumPartyMembers() return party or 0 end
function GetNumRaidMembers() return raid or 0 end
function IsInGuild() return guild or false end
function IsRaidLeader() return leader or false end
function IsRaidOfficer() return false end
function GetBattlefieldStatus(i) return bg and i==1 and "active" or "none" end
function GetChannelList()
    if triples then return 2,"Общий",false,5,"Торговля",false end
    return 2,"Общий",5,"Торговля"
end
function GetChannelName(n)
    if n=="Общий" then return 2,n end
    if n=="Торговля" then return 5,n end
    return 0
end
function time() return now end
function ReloadUI() reloaded=true end
function ChatEdit_ChooseBoxForSend() return chat end
function ChatEdit_ActivateChat(b) focus=b end
function ChatEdit_OnEscapePressed(b) b.text=""; focus=nil end
chat=CreateFrame("EditBox","ChatFrame1EditBox")
chat.attrs.stickyType="PARTY"
DEFAULT_CHAT_FRAME.editBox=chat
function event(e,n)
    for _,f in ipairs(frames) do if f.scripts.OnEvent then f.scripts.OnEvent(f,e,n) end end
end
function tick(dt)
    for _,f in ipairs(frames) do if f.scripts.OnUpdate then f.scripts.OnUpdate(f,dt or 0.02) end end
end
function typ(s) if focus then focus.text=focus.text..s end end
KikitaUI={apiVersion=1}
local U=KikitaUI
U.Frame=CreateFrame
function U.Dialog(name) local f=CreateFrame("Frame",name); f:Hide(); return f end
function U.Label(p,t) local f=CreateFrame("Label",nil,p); f:SetText(t); return f end
function U.Button(p,o) local f=CreateFrame("Button",nil,p); f:SetText(o.label); f.action=o.onClick; return f end
function U.Keybind(p,v,cb)
    local f=CreateFrame("Button",nil,p); f.value=v; f.change=cb
    function f:CancelCapture() end
    return f
end
function U.Segmented(p,o,v,cb) local f=CreateFrame("Frame",nil,p); f.value=v; f.change=cb; return f end
function U.Dropdown(p,w,v,cb,items) local f=CreateFrame("Frame",nil,p); f.value=v; f.change=cb; f.items=items; return f end
function U.Check(p,l,v,cb) local f=CreateFrame("Frame",nil,p); f.checked=v; f.change=cb; return f end
function U.Input(p,w,v,cb) local f=CreateFrame("EditBox",nil,p); f.text=v; f.change=cb; f.editBox=f; return f end
function U.TextArea(p,w,a,b,v,cb)
    local f=CreateFrame("Frame",nil,p); f.editBox=CreateFrame("EditBox",nil,f)
    f.editBox.text=v; f.change=cb; return f
end
function U.Scroll(p,w,h)
    local f=CreateFrame("Frame",nil,p)
    f.scroll=CreateFrame("ScrollFrame",nil,f)
    function f:SetContent(c) self.content=c end
    function f:SyncScroll() end
    return f
end
KikitaSettingsIO={OpenTransfer=function(i,id) transfer={i,id} end}
'''.encode())

for path in root.rglob("*.lua"):
    # Компиляция всех файлов, в том числе локального UI fallback.
    result = lua.eval(b"function(s) local f,e=loadstring(s); return f~=nil,e end")(path.read_bytes())
    assert result[0], (path, result[1])

lua.execute(b'locale="ruRU"; function GetLocale() return locale end; NS={}')
run = lua.eval(b"function(code) assert(loadstring(code))('KikitaWoWVoiceInput', NS) end")
toc = (root / "KikitaWoWVoiceInput.toc").read_text(encoding="utf-8").splitlines()
assert not any("/" in line for line in toc if line.endswith(".lua"))
for line in toc:
    # UI, перенос настроек и State.lua здесь подменены заглушками.
    if line.startswith(("Lib\\Locale", "Locales\\")) or line in ("Core.lua", "SettingsData.lua", "Channels.lua", "Indicator.lua", "Settings.lua"):
        run((root / line.replace("\\", "/")).read_bytes())
lua.execute(r'''
KikitaWoWVoice_State={written=now,stamp=5,key="BUTTON4",mic="local",lang="uk",words="test",autoSend=false,sounds=true}
event("ADDON_LOADED","KikitaWoWVoiceInput")
event("PLAYER_LOGIN")
assert(binds["ALT-CTRL-SHIFT-F11"]=="KikitaWoWVoiceTrigger")
local K=KikitaWoWVoice
assert(K.Settings.key=="BUTTON4" and K.Settings.mic=="local" and K.Settings.mode=="hold")
assert(K.BindingMap(K.Settings.bindings,K.Settings.key).CURRENT=="BUTTON4")
local choices=K.ChannelChoices()
assert(#choices==12)
assert(K.ChannelReason("PARTY")=="Нет группы")
assert(K.ResolveChannel("C"..("Общий"):gsub(".",function(c) return ("%02X"):format(c:byte()) end)).target==2)
triples=true
assert(#K.ChannelChoices()==#choices)
assert(not K.ResolveChannel("PARTY") and not K.ResolveChannel("GUILD"))
party,raid,guild,leader,bg=2,5,true,true,true
assert(#K.ChannelChoices()==12 and not K.ChannelReason("PARTY"))
assert(K.ResolveChannel("RAID_WARNING").kind=="RAID_WARNING")
assert(K.ResolveChannel("OFFICER").kind=="OFFICER")
assert(not K.ResolveChannel("WHISPER"))
K.Settings.whisperTarget="Игрок"
assert(K.ResolveChannel("WHISPER").target=="Игрок")
assert(K.ValidateBindings("SAY=CTRL-BUTTON4;GUILD=ALT-F8"))
local encoded=K.EncodeBindings({SAY="CTRL-=",GUILD="SHIFT-;",YELL="CTRL-%"})
assert(K.ValidateBindings(encoded))
local decoded=K.BindingMap(encoded)
assert(decoded.SAY=="CTRL-=" and decoded.GUILD=="SHIFT-;" and decoded.YELL=="CTRL-%")
assert(not K.ValidateBindings("SAY=CTRL-%xx"))
assert(not K.ValidateBindings("SAY=F8;GUILD=F8"))
assert(not K.ValidateBindings("BAD=F8"))
assert(not K.PrepareImport({lang="xx"},2))
K.Settings.lang="xx"
assert(K.ExportSettings().lang=="xx" and K.PrepareImport({lang="xx"},2))
K.Settings.lang="uk"
assert(K.PrepareImport({lang="pl"},2))
local old=K.ExportSettings()
assert(old.mic==nil)
local p=assert(K.PrepareImport({key="F9",lang="en",autoSend=true},1))
assert(K.Settings.key=="BUTTON4")
assert(p.apply() and K.Settings.key=="F9" and K.Settings.mic=="local")
assert(p.rollback() and K.Settings.key=="BUTTON4")
assert(not K.PrepareImport({mode="wrong"},2))
assert(not K.PrepareImport({},3))
assert(not K.PrepareImport({bindings="SAY=F8;GUILD=F8"},2))
SlashCmdList.KIKITAWOWVOICE()
assert(KikitaWoWVoiceWindow:IsShown())
SlashCmdList.KIKITAWOWVOICE()
assert(KikitaWoWVoiceWindow:IsShown())
assert(KikitaAddonsRegistry["voice-input"].settingsVersion==2)
assert(K.SaveSettings({key="F8",bindings="GUILD=F8",mode="toggle",mic="local"},false)==nil)
assert(K.Settings.mode=="toggle" and K.Settings.bindings=="GUILD=F8")
'''.encode())

def frame(kind, text):
    data = bytes([kind]) + text.encode()
    checksum = sum((i + 1) * b for i, b in enumerate(data)) % 65521
    data += checksum.to_bytes(2, "big")
    return "Y" + "".join(chr(65 + (b >> 4)) + chr(65 + (b & 15)) for b in data) + "Z"

def dictate(kind, text):
    lua.execute(b'KikitaWoWVoiceTrigger.scripts.OnClick(); typ("#KV#"); tick()')
    for part in range(0, len(frame(kind, text)), 64):
        lua.globals().typ(frame(kind, text)[part:part + 64].encode())
        lua.globals().tick(0.02)
    for _ in range(20):
        lua.globals().tick(0.5)

dictate(4, "GUILD\nПривет, гильдия!")
assert lua.eval(b'sent[1][1]') == "Привет, гильдия!".encode()
assert lua.eval(b'sent[1][2]') == b"GUILD"
lua.execute(b"sent={}; guild=false")
dictate(4, "GUILD\nНе отправлять")
assert lua.eval(b"sent[1]") is None
# Части длинного сообщения: не больше 250 байт и только целые буквы любого языка.
split = lua.eval(b"function(t,n) local p=KikitaWoWVoice.Split(t,n); return table.concat(p,'\\n') end")
for word in ("Příliš", "żółć", "coração", "Привіт"):
    for text in (word * 120, " ".join([word] * 120)):
        parts = split(text.encode(), 250).split(b"\n")
        assert all(len(p) <= 250 and p.decode() for p in parts)
        assert b"".join(parts).replace(b" ", b"") == text.replace(" ", "").encode()

# Язык до первой связи с программой берётся у клиента, неподдержанный заменяет английский.
for locale, want in ((b"ruRU", b"ru"), (b"esMX", b"es"), (b"deDE", b"en"), (b"enGB", b"en")):
    lua.globals().locale = locale
    lua.execute(b"function GetLocale() return locale end")
    run((root / "SettingsData.lua").read_bytes())
    assert lua.eval(b"KikitaWoWVoice.Defaults.lang") == want
# Сообщения программы: метка причины переводится, старый текст показывается как есть.
notice = lua.eval(b"function(t) return KikitaWoWVoice.Notice(t) end")
tagged = "Микрофон молчит: подробности|Hkv:silent|h|h".encode()
for locale, want in ((b"ruRU", "Микрофон молчит: подробности"), (b"enUS", "Microphone is silent. Pick another in /kiv."),
                     (b"deDE", "Microphone is silent. Pick another in /kiv.")):
    lua.globals().locale = locale
    assert notice(tagged).decode() == want
    assert notice("Старая программа".encode()).decode() == "Старая программа"
    assert notice("Новая причина|Hkv:future|h|h".encode()).decode() == "Новая причина"
print("Voice Lua 5.1: OK")

# Локали: ruRU, enUS, deDE.
check = lua51.LuaRuntime()
check.globals().arg = check.table_from([str(Path(__file__).resolve().parents[1])])
check.execute((Path(__file__).resolve().parent / "locale.lua").read_text(encoding="utf-8"))
