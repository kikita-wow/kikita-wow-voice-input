-- Приём текста от программы и отправка его в чат.
--
-- Клиент 3.3.5 принимает ввод не в Unicode, а в кодировке системы и раскладки,
-- поэтому кириллица на нерусской Windows превращается в "???". Программа шлёт
-- только заглавные латинские буквы, а здесь они снова становятся UTF-8.
--
-- Порядок:
--   1. Программа жмёт ALT-CTRL-SHIFT-F11. Если никакое поле ввода не активно,
--      срабатывает TRIGGER и фокус получает невидимое поле receiver.
--   2. Программа печатает MARKER. Если поле ввода уже было открыто, клавиша из
--      п.1 до нас не дошла, а метка попала в это поле: стираем её и забираем фокус.
--   3. Программа печатает кадр Y<данные>Z, данные: по две буквы A-P на байт.
--      Байты: вид, текст в UTF-8, контрольная сумма (2 байта).
-- Enter программа не нажимает никогда: без аддона в чат ничего не уйдёт.

local _, ns = ...
local L = ns.L
local ADDON = "KikitaWoWVoice"
-- На этом языке программа пишет свои сообщения.
local PROGRAM_LOCALE = "ruRU"
local TRIGGER_KEY = "ALT-CTRL-SHIFT-F11"
local MARKER = "#KV#"
local KIND_SEND, KIND_INSERT, KIND_NOTICE, KIND_ROUTE_SEND, KIND_ROUTE_INSERT = 1, 2, 3, 4, 5
local MAX_BYTES = 250      -- предел одного сообщения чата 255 байт
local SEND_INTERVAL = 0.7  -- пауза между частями длинного текста
local TIMEOUT = 3          -- не держать клавиатуру, если кадр не пришёл

local KV = {}
KikitaWoWVoice = KV

function KV.Print(text)
	DEFAULT_CHAT_FRAME:AddMessage("|cFF7FBFFFKikita WoW Voice Input|r: " .. text)
end

-- Сообщение программы: готовый русский текст, в новых версиях с невидимой меткой
-- причины |Hkv:код|h|h в конце (старый аддон показывает только текст).
-- Прочим клиентам показываем перевод по коду, без известного кода - как есть.
function KV.Notice(text)
	local body, code = text:match("^(.-)|Hkv:([%w_]+)|h|h$")
	if not code then
		return text
	end
	local key = "notice." .. code
	local translated = L(key)
	if GetLocale() == PROGRAM_LOCALE or translated == key then
		return body
	end
	return translated
end

-- ---------------------------------------------------------------- кадр

-- Возвращает вид и текст, либо nil, если кадра ещё нет, либо false, если он битый.
function KV.Decode(raw)
	local body = raw:gsub("[^A-Z]", ""):match("Y([A-P]*)Z")
	if not body then
		return nil
	end
	if #body % 2 == 1 or #body < 6 then
		return false
	end
	local bytes, sum = {}, 0
	for i = 1, #body, 2 do
		bytes[#bytes + 1] = (body:byte(i) - 65) * 16 + body:byte(i + 1) - 65
	end
	local n = #bytes
	for i = 1, n - 2 do
		sum = (sum + bytes[i] * i) % 65521
	end
	if sum ~= bytes[n - 1] * 256 + bytes[n] then
		return false
	end
	local out = {}
	for i = 2, n - 2 do
		out[#out + 1] = string.char(bytes[i])
	end
	return bytes[1], table.concat(out)
end

-- Режет текст на части не длиннее limit байт: по пробелам, не разрывая букв UTF-8.
function KV.Split(text, limit)
	local parts = {}
	while #text > limit do
		local cut = limit
		while cut > 0 and text:byte(cut + 1) >= 128 and text:byte(cut + 1) < 192 do
			cut = cut - 1
		end
		local space
		for i = cut + 1, 2, -1 do
			if text:byte(i) == 32 then
				space = i
				break
			end
		end
		if space then
			cut = space - 1
		end
		parts[#parts + 1] = text:sub(1, cut)
		text = text:sub(cut + 1):gsub("^ +", "")
	end
	if text ~= "" then
		parts[#parts + 1] = text
	end
	return parts
end

-- ---------------------------------------------------------------- отправка

local queue, wait = {}, 0

local function chatBox()
	return ChatEdit_ChooseBoxForSend and ChatEdit_ChooseBoxForSend() or DEFAULT_CHAT_FRAME.editBox
end

-- Куда ушло бы сообщение, набранное в этом поле руками.
local function destination(box, attribute)
	local kind = box:GetAttribute(attribute) or "SAY"
	if (kind == "PARTY" and GetNumPartyMembers() == 0)
		or ((kind == "RAID" or kind == "BATTLEGROUND") and GetNumRaidMembers() == 0)
		or ((kind == "GUILD" or kind == "OFFICER") and not IsInGuild()) then
		kind = "SAY"
	end
	local target
	if kind == "WHISPER" or kind == "BN_WHISPER" then
		target = box:GetAttribute("tellTarget")
	elseif kind == "CHANNEL" or kind == "BN_CONVERSATION" then
		target = box:GetAttribute("channelTarget")
	end
	return { kind = kind, target = target, language = box.language }
end

local function sendNow(text, to)
	if to.route and KV.ResolveChannel then
		local resolved, reason = KV.ResolveChannel(to.route)
		if not resolved then
			KV.Print(reason or L("channel.unavailable"))
			return
		end
		to = resolved
	end
	if to.kind == "BN_WHISPER" then
		local id = BNet_GetPresenceID(to.target)
		if id then
			BNSendWhisper(id, text)
		end
	elseif to.kind == "BN_CONVERSATION" then
		BNSendConversationMessage(tonumber(to.target), text)
	else
		SendChatMessage(text, to.kind, to.language, to.target)
	end
end

local function send(text, to)
	for _, part in ipairs(KV.Split(text, MAX_BYTES)) do
		queue[#queue + 1] = { part, to }
	end
end

-- ---------------------------------------------------------------- приём

local receiver = KikitaUI.Frame("EditBox", "KikitaWoWVoiceReceiver", UIParent)
receiver:SetAutoFocus(false)
receiver:SetMultiLine(false)
receiver:SetMaxLetters(0)
receiver:SetFontObject(ChatFontNormal)
receiver:SetWidth(1)
receiver:SetHeight(1)
receiver:SetPoint("BOTTOMLEFT", UIParent, "BOTTOMLEFT", 0, 0)
receiver:SetAlpha(0)
receiver:EnableMouse(false)

local active, elapsedActive, origin

local function begin(box, text)
	if active then
		return
	end
	active, elapsedActive = true, 0
	origin = nil
	if box then
		local name = box:GetName() or ""
		local isChat = name:match("^ChatFrame%d+EditBox$") and true or false
		origin = { box = box, text = text, isChat = isChat }
		if isChat then
			origin.to = destination(box, "chatType")
		end
	end
	receiver:SetText("")
	receiver:SetFocus()
end

local function openChatWith(text)
	local box = chatBox()
	ChatEdit_ActivateChat(box)
	box:SetText(text)
end

local function finish(kind, text)
	local from = origin
	active, origin = false, nil
	receiver:SetText("")
	receiver:ClearFocus()

	-- Всё, кроме отправки: вернуть игроку его поле ввода, как было.
	local function restore(extra)
		if not from then
			return false
		end
		local joined = from.text
		if extra then
			joined = joined .. ((joined == "" or joined:match("%s$")) and "" or " ") .. extra
		end
		if from.isChat then
			ChatEdit_ActivateChat(from.box)
		else
			from.box:SetFocus()
		end
		from.box:SetText(joined)
		return true
	end

	if kind == KIND_ROUTE_SEND or kind == KIND_ROUTE_INSERT then
		local route, body
		if text then route, body = text:match("^([^\n]+)\n(.*)$") end
		if not route then return end
		local to, reason
		if KV.ResolveChannel then to, reason = KV.ResolveChannel(route) end
		if not to then
			KV.Print(reason or L("channel.unavailable"))
			restore()
			return
		end
		if kind == KIND_ROUTE_INSERT then
			if from and not from.isChat then restore() end
			local box = from and from.isChat and from.box or chatBox()
			ChatEdit_ActivateChat(box)
			box:SetAttribute("chatType", to.kind)
			if to.kind == "CHANNEL" then box:SetAttribute("channelTarget", to.target) end
			if to.kind == "WHISPER" then box:SetAttribute("tellTarget", to.target) end
			local prefix = from and from.isChat and from.text or ""
			if prefix:sub(1, 1) == "/" then prefix = "" end
			box:SetText(prefix .. ((prefix == "" or prefix:match("%s$")) and "" or " ") .. body)
			if ChatEdit_UpdateHeader then ChatEdit_UpdateHeader(box) end
			return
		end
		send(body, to)
		restore()
	elseif kind == KIND_SEND then
		if not from then
			send(text, destination(chatBox(), "stickyType"))
		elseif from.isChat and from.text:sub(1, 1) ~= "/" then
			-- Чат был открыт: дополняем набранное и отправляем, как по Enter.
			local gap = (from.text == "" or from.text:match("%s$")) and "" or " "
			send(from.text .. gap .. text, from.to)
			from.box:SetText("")
			ChatEdit_OnEscapePressed(from.box)
		else
			restore(text)
		end
	elseif kind == KIND_INSERT then
		if not restore(text) then
			openChatWith(text)
		end
	else
		restore()
		if text then
			UIErrorsFrame:AddMessage(KV.Notice(text), 1, 0.3, 0.3, 1, 5)
		end
	end
end

receiver:SetScript("OnEscapePressed", function()
	finish(KIND_NOTICE)
end)

local trigger = KikitaUI.Frame("Button", "KikitaWoWVoiceTrigger", UIParent)
trigger:RegisterForClicks("AnyDown", "AnyUp")
trigger:SetScript("OnClick", function()
	begin()
end)

local function bindTrigger()
	if InCombatLockdown() then
		return false
	end
	SetOverrideBindingClick(trigger, true, TRIGGER_KEY, "KikitaWoWVoiceTrigger")
	return true
end

local function onUpdate(_, elapsed)
	wait = wait - elapsed
	if queue[1] and wait <= 0 then
		local item = table.remove(queue, 1)
		wait = SEND_INTERVAL
		sendNow(item[1], item[2])
	end

	if active then
		elapsedActive = elapsedActive + elapsed
		local kind, text = KV.Decode(receiver:GetText() or "")
		if kind then
			finish(kind, text)
		elseif kind == false then
			finish(KIND_NOTICE, L("msg.damaged"))
		elseif elapsedActive > TIMEOUT then
			finish(KIND_NOTICE)
		end
		return
	end

	local box = GetCurrentKeyBoardFocus()
	if box and box ~= receiver and box.GetText then
		local text = box:GetText()
		local at = text and text:find(MARKER, 1, true)
		if at then
			text = text:sub(1, at - 1) .. text:sub(at + #MARKER)
			box:SetText(text)
			begin(box, text)
		end
	end
end

local events = KikitaUI.Frame("Frame")
events:RegisterEvent("ADDON_LOADED")
events:RegisterEvent("PLAYER_LOGIN")
events:SetScript("OnUpdate", onUpdate)
events:SetScript("OnEvent", function(self, event, name)
	if event == "ADDON_LOADED" then
		if name == ADDON or name == "KikitaWoWVoiceInput" then
			self:UnregisterEvent("ADDON_LOADED")
			KV.LoadSettings()
		end
	elseif event == "PLAYER_LOGIN" then
		if not bindTrigger() then
			self:RegisterEvent("PLAYER_REGEN_ENABLED")
		end
		KV.Greet()
	elseif event == "PLAYER_REGEN_ENABLED" then
		if bindTrigger() then
			self:UnregisterEvent("PLAYER_REGEN_ENABLED")
		end
	end
end)
