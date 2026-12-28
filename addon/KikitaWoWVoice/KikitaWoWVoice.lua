-- KikitaWoWVoice.lua — мост голосового ввода Kikita WoW Voice.
--
-- Зачем: в 3.3.5 нажатие Enter в поле чата ПОСЛЕ отправки закрывает поле
-- (ChatEdit_OnEnterPressed -> OnEscapePressed -> SetText("") + Hide).
-- Поэтому наивная схема "Enter -> напечатать -> Enter" ломается, если чат
-- уже открыт. Внешний помощник (KikitaWoWVoice.exe) по секретной комбинации
-- Ctrl+Alt+Shift+V гарантирует, что чат закрыт, и его последующий Enter
-- ТОЧНО открывает поле ввода.
--
-- Установка (один раз, в игре):
--   1. Создай макрос с текстом:  /kiv go
--   2. Назначь на него клавишу Ctrl+Alt+Shift+V
--      (Настройки -> Сочетания клавиш -> Макросы)
--
-- Команды:
--   /kiv          - статус моста
--   /kiv go       - секретный сигнал помощника (закрывает чат)
--   /kiv test     - проверить, что чат закрывается

local ADDON = "KikitaWoWVoice"

-- Закрывает активное поле ввода чата (как Esc), если оно открыто.
-- Возвращает true, если что-то закрывали.
function KikitaWoWVoice_EnsureClosed()
	local eb = ChatEdit_GetActiveWindow and ChatEdit_GetActiveWindow()
	if eb and ChatEdit_OnEscapePressed then
		-- то же самое, что нажать Esc в чате: очистить и скрыть поле
		ChatEdit_OnEscapePressed(eb)
		return true
	end
	return false
end

local function say(text)
	DEFAULT_CHAT_FRAME:AddMessage(text)
end

local function handle(raw)
	local msg = strlower(strtrim(raw or ""))
	if msg == "go" then
		KikitaWoWVoice_EnsureClosed()
	elseif msg == "test" then
		if KikitaWoWVoice_EnsureClosed() then
			say("|cFF33FF33KikitaWoWVoice|r: мост активен, чат закрыт.")
		else
			say("|cFFFF3333KikitaWoWVoice|r: чат и так был закрыт (открой чат и повтори /kiv test).")
		end
	else
		say("|cFF7FBFFFKikita WoW Voice|r: мост загружен. Разово: макрос |cFFFFFFFF/kiv go|r + бинд Ctrl+Alt+Shift+V (Сочетания клавиш -> Макросы). Клавишу PTT меняет значок в трее.")
	end
end

local f = CreateFrame("Frame")
f:RegisterEvent("ADDON_LOADED")
f:SetScript("OnEvent", function(self, event, addon)
	if addon ~= ADDON then
		return
	end
	self:UnregisterEvent("ADDON_LOADED")

	SLASH_KIWV1 = "/kiv"
	SLASH_KIWV2 = "/kikita"
	SLASH_VOICECHAT = "/vc" -- legacy-алиас (старые макросы /vc go продолжают работать)
	SlashCmdList["KIWV"] = handle
	SlashCmdList["VOICECHAT"] = handle

	handle("")
end)