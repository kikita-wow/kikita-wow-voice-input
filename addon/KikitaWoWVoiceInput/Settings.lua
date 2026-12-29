-- Окно настроек: /kiv или Интерфейс -> Модификации -> Kikita WoW Voice Input.
--
-- Аддону нельзя ни видеть устройства Windows, ни писать файлы. Список микрофонов
-- программа кладёт в State.lua, а выбор игрока уходит обратно через
-- SavedVariables, которые клиент сохраняет при перезагрузке интерфейса.

local KV = KikitaWoWVoice
local MAX_MICS = 10
local MAX_WORDS = 1500
local FIELDS = { "key", "mic", "lang", "words", "autoSend", "sounds" }
local DEFAULTS = { key = "ALT-CTRL-V", mic = "", lang = "ru", words = "", autoSend = true, sounds = true }
local LANGS = { { "ru", "Русский" }, { "en", "English" }, { "uk", "Українська" } }
local MODIFIERS = {
	LSHIFT = true, RSHIFT = true, LCTRL = true, RCTRL = true, LALT = true, RALT = true,
	SHIFT = true, CTRL = true, ALT = true, UNKNOWN = true,
}
local MOUSE = { MiddleButton = "BUTTON3", Button4 = "BUTTON4", Button5 = "BUTTON5" }

local current, draft = {}, {}
local window, panel

local function copy(from, to)
	for _, field in ipairs(FIELDS) do
		local value = from and from[field]
		if value == nil then
			value = DEFAULTS[field]
		end
		to[field] = value
	end
end

-- Настройки меняются и здесь, и в значке у часов: верно то, что изменено позже.
function KV.LoadSettings()
	local state = KikitaWoWVoice_State
	local saved = KikitaWoWVoiceDB
	if saved and saved.stamp and saved.stamp > (state and state.stamp or 0) then
		copy(saved, current)
	else
		copy(state, current)
	end
end

local function programRunning()
	local state = KikitaWoWVoice_State
	return state and state.written and math.abs(time() - state.written) < 120
end

local function keyText(key)
	return (key:gsub("ALT%-", "Alt+"):gsub("CTRL%-", "Ctrl+"):gsub("SHIFT%-", "Shift+")
		:gsub("BUTTON(%d)$", "Мышь %1"))
end

function KV.Greet()
	if programRunning() then
		KV.Print("удерживайте |cFFFFFFFF" .. keyText(current.key) .. "|r и говорите. Настройки: |cFFFFFFFF/kiv|r")
	else
		KV.Print("|cFFFF5555программа не запущена|r, голосовой ввод не работает. Запустите KikitaWoWVoice.exe и введите /reload")
	end
end

-- ---------------------------------------------------------------- элементы

-- Шаблоны клиента обращаются к частям элемента по имени, поэтому имя обязательно.
local widgets = 0
local function widgetName()
	widgets = widgets + 1
	return "KikitaWoWVoiceWidget" .. widgets
end

local function label(parent, text, x, y, font)
	local s = parent:CreateFontString(nil, "ARTWORK", font or "GameFontNormal")
	s:SetPoint("TOPLEFT", x, y)
	s:SetJustifyH("LEFT")
	s:SetText(text)
	return s
end

local function button(parent, text, width, x, y)
	local b = CreateFrame("Button", widgetName(), parent, "UIPanelButtonTemplate")
	b:SetWidth(width)
	b:SetHeight(24)
	b:SetPoint("TOPLEFT", x, y)
	b:SetText(text)
	return b
end

local function option(parent, template, onClick)
	local b = CreateFrame("CheckButton", widgetName(), parent, template)
	b:SetWidth(20)
	b:SetHeight(20)
	b.label = b:CreateFontString(nil, "ARTWORK", "GameFontHighlight")
	b.label:SetPoint("LEFT", b, "RIGHT", 4, 0)
	b.label:SetJustifyH("LEFT")
	b:SetScript("OnClick", onClick)
	return b
end

local function setOption(b, text, width)
	b.label:SetWidth(width)
	b.label:SetHeight(14)
	b.label:SetText(text)
	b:SetHitRectInsets(0, -width, 0, 0)
end

local function radio(parent, onClick)
	return option(parent, "UIRadioButtonTemplate", onClick)
end

-- Поле в несколько строк с прокруткой.
local function textArea(parent, width, height, x, y, onChange)
	local back = CreateFrame("Frame", nil, parent)
	back:SetWidth(width)
	back:SetHeight(height)
	back:SetPoint("TOPLEFT", x, y)
	back:SetBackdrop({
		bgFile = "Interface\\Tooltips\\UI-Tooltip-Background",
		edgeFile = "Interface\\Tooltips\\UI-Tooltip-Border",
		tile = true, tileSize = 16, edgeSize = 12,
		insets = { left = 3, right = 3, top = 3, bottom = 3 },
	})
	back:SetBackdropColor(0, 0, 0, 0.6)
	local scroll = CreateFrame("ScrollFrame", widgetName(), back, "UIPanelScrollFrameTemplate")
	scroll:SetPoint("TOPLEFT", 7, -7)
	scroll:SetPoint("BOTTOMRIGHT", -28, 6)
	local box = CreateFrame("EditBox", widgetName(), scroll)
	box:SetMultiLine(true)
	box:SetAutoFocus(false)
	box:SetMaxLetters(MAX_WORDS)
	box:SetFontObject(ChatFontNormal)
	box:SetWidth(width - 38)
	box:SetHeight(height)
	scroll:SetScrollChild(box)
	box:SetScript("OnEscapePressed", box.ClearFocus)
	box:SetScript("OnTextChanged", function(self)
		ScrollingEdit_OnTextChanged(self, scroll)
		onChange(self:GetText())
	end)
	box:SetScript("OnCursorChanged", ScrollingEdit_OnCursorChanged)
	box:SetScript("OnUpdate", function(self, elapsed)
		ScrollingEdit_OnUpdate(self, elapsed, scroll)
	end)
	back:EnableMouse(true)
	back:SetScript("OnMouseDown", function()
		box:SetFocus()
	end)
	return box
end

-- ---------------------------------------------------------------- окно

local function changed()
	for _, field in ipairs(FIELDS) do
		if draft[field] ~= current[field] then
			return true
		end
	end
	return false
end

local function stopCapture()
	window.capturing = false
	window:EnableKeyboard(false)
	window.capture:Hide()
end

local function refresh()
	window.keyButton:SetText(window.capturing and "Нажмите клавишу…" or keyText(draft.key))
	local bare = #draft.key == 1 or draft.key:byte() >= 128 or draft.key == "SPACE"
	window.keyHint:SetText(bare and "|cFFFFAA00Эту клавишу нельзя будет использовать в чате|r"
		or "Удерживайте её, пока говорите")
	for _, r in ipairs(window.mics) do
		r:SetChecked(r.value == draft.mic)
	end
	for _, r in ipairs(window.langs) do
		r:SetChecked(r.value == draft.lang)
	end
	window.autoSend:SetChecked(draft.autoSend)
	window.sounds:SetChecked(draft.sounds)
	if changed() then
		window.apply:Enable()
	else
		window.apply:Disable()
	end
end

local function captured(key)
	if key ~= "ESCAPE" then
		if MODIFIERS[key] then
			return
		end
		if key == "ENTER" or key == "NUMPADENTER" or key == "PRINTSCREEN" then
			return
		end
		local prefix = (IsAltKeyDown() and "ALT-" or "") .. (IsControlKeyDown() and "CTRL-" or "")
			.. (IsShiftKeyDown() and "SHIFT-" or "")
		draft.key = prefix .. key
	end
	stopCapture()
	refresh()
end

local function apply()
	KikitaWoWVoiceDB = { stamp = math.max(time(), (KikitaWoWVoice_State and KikitaWoWVoice_State.stamp or 0) + 1) }
	copy(draft, KikitaWoWVoiceDB)
	ReloadUI()
end

local function build()
	local f = CreateFrame("Frame", "KikitaWoWVoiceWindow", UIParent)
	window = f
	f:SetWidth(400)
	f:SetPoint("CENTER")
	f:SetFrameStrata("DIALOG")
	f:SetToplevel(true)
	f:SetBackdrop({
		bgFile = "Interface\\DialogFrame\\UI-DialogBox-Background",
		edgeFile = "Interface\\DialogFrame\\UI-DialogBox-Border",
		tile = true, tileSize = 32, edgeSize = 32,
		insets = { left = 11, right = 12, top = 12, bottom = 11 },
	})
	f:EnableMouse(true)
	f:SetMovable(true)
	f:SetClampedToScreen(true)
	f:RegisterForDrag("LeftButton")
	f:SetScript("OnDragStart", f.StartMoving)
	f:SetScript("OnDragStop", f.StopMovingOrSizing)
	f:SetScript("OnKeyDown", function(_, key)
		captured(key)
	end)
	f:SetScript("OnHide", stopCapture)
	tinsert(UISpecialFrames, "KikitaWoWVoiceWindow")

	local close = CreateFrame("Button", widgetName(), f, "UIPanelCloseButton")
	close:SetPoint("TOPRIGHT", -6, -6)
	label(f, "Голосовой ввод", 22, -20, "GameFontNormalLarge")

	label(f, "Клавиша", 22, -52)
	f.keyButton = button(f, "", 170, 22, -70)
	f.keyButton:SetScript("OnClick", function()
		f.capturing = true
		f:EnableKeyboard(true)
		f.capture:Show()
		refresh()
	end)
	f.keyHint = label(f, "", 22, -98, "GameFontHighlightSmall")

	-- Пока ждём клавишу, прозрачный слой поверх кнопки ловит и кнопки мыши.
	f.capture = CreateFrame("Button", nil, f)
	f.capture:SetAllPoints(f)
	f.capture:SetFrameLevel(f:GetFrameLevel() + 20)
	f.capture:RegisterForClicks("AnyUp")
	f.capture:SetScript("OnClick", function(_, mouse)
		captured(MOUSE[mouse] or "ESCAPE")
	end)
	f.capture:Hide()

	label(f, "Микрофон", 22, -122)
	local y = -140
	f.mics = {}
	local list = { { id = "", name = "По умолчанию (как в Windows)" } }
	local known = draft.mic == ""
	for i, mic in ipairs(KikitaWoWVoice_State and KikitaWoWVoice_State.mics or {}) do
		if i <= MAX_MICS then
			list[#list + 1] = mic
			known = known or mic.id == draft.mic
		end
	end
	if not known then
		list[#list + 1] = { id = draft.mic, name = "|cFF999999Выбранный микрофон отключён|r" }
	end
	for _, mic in ipairs(list) do
		local r = radio(f, function(self)
			draft.mic = self.value
			refresh()
		end)
		r.value = mic.id
		r:SetPoint("TOPLEFT", 24, y)
		setOption(r, mic.name, 320)
		f.mics[#f.mics + 1] = r
		y = y - 20
	end
	button(f, "Обновить список", 140, 22, y - 4):SetScript("OnClick", function()
		ReloadUI()
	end)
	y = y - 40

	label(f, "Язык речи", 22, y)
	f.langs = {}
	for i, lang in ipairs(LANGS) do
		local r = radio(f, function(self)
			draft.lang = self.value
			refresh()
		end)
		r.value = lang[1]
		r:SetPoint("TOPLEFT", 24 + (i - 1) * 115, y - 18)
		setOption(r, lang[2], 85)
		f.langs[i] = r
	end
	y = y - 46

	label(f, "Сложные слова через запятую", 22, y)
	f.words = textArea(f, 354, 62, 22, y - 16, function(text)
		draft.words = strtrim((text:gsub("[,%s]*\n%s*", ", ")))
		refresh()
	end)
	label(f, "Не помогло? Напишите замену: голди шоны = галдишоны", 22, y - 82, "GameFontHighlightSmall")
	y = y - 104

	f.autoSend = option(f, "UICheckButtonTemplate", function(self)
		draft.autoSend = self:GetChecked() and true or false
		refresh()
	end)
	f.autoSend:SetPoint("TOPLEFT", 22, y)
	setOption(f.autoSend, "Сразу отправлять в чат", 300)
	f.sounds = option(f, "UICheckButtonTemplate", function(self)
		draft.sounds = self:GetChecked() and true or false
		refresh()
	end)
	f.sounds:SetPoint("TOPLEFT", 22, y - 22)
	setOption(f.sounds, "Звук начала и конца записи", 300)
	y = y - 54

	f.apply = button(f, "Применить", 120, 22, y)
	f.apply:SetScript("OnClick", apply)
	label(f, programRunning() and "Интерфейс перезагрузится за пару секунд"
		or "|cFFFF5555Программа KikitaWoWVoice не запущена|r", 152, y - 6, "GameFontHighlightSmall")
	button(f,"Экспорт",120,22,y-36):SetScript("OnClick",function() KikitaSettingsIO.OpenTransfer(false,"voice-input") end)
	button(f,"Импорт",120,152,y-36):SetScript("OnClick",function() KikitaSettingsIO.OpenTransfer(true,"voice-input") end)
	f:SetHeight(-y + 84)
	f:Hide()
end

function KV.OpenSettings()
	if not window then
		copy(current, draft)
		build()
	elseif window:IsShown() then
		window:Hide()
		return
	end
	copy(current, draft)
	window.words:SetText(draft.words)
	refresh()
	window:Show()
end

SLASH_KIKITAWOWVOICE1 = "/kiv"
SlashCmdList["KIKITAWOWVOICE"] = KV.OpenSettings

-- Ecosystem settings API 1. The addon owns both its data and its migrations;
-- the optional hub only invokes these functions.
function KV.ExportSettings()
    local result={}
    for _,field in ipairs(FIELDS) do
        if field~="mic" then
            local value=current[field]
            if value==nil then value=DEFAULTS[field] end
            result[field]=value
        end
    end
    return result
end
function KV.PrepareImport(data,schema)
    if schema~=1 then return nil,"Неподдерживаемая схема Voice: "..tostring(schema) end
    if type(data)~="table" then return nil,"Voice: ожидается объект настроек" end
    local normalized={}
    copy(DEFAULTS,normalized)
    for _,field in ipairs(FIELDS) do
        if field~="mic" and data[field]~=nil then
            if type(data[field])~=type(DEFAULTS[field]) then return nil,"Voice: неверный тип "..field end
            normalized[field]=data[field]
        end
    end
    if normalized.lang~="ru" and normalized.lang~="en" and normalized.lang~="uk" then return nil,"Voice: неизвестный язык" end
    if #normalized.words>MAX_WORDS or #normalized.key<1 or #normalized.key>64 or normalized.key:find('[%z\1-\31]') then return nil,"Voice: неверные слова или клавиша" end
    normalized.mic=current.mic or DEFAULTS.mic
    local old
    if KikitaWoWVoiceDB then old={};for k,v in pairs(KikitaWoWVoiceDB) do old[k]=v end end
    return {summary="Voice: клавиша, язык, слова и параметры записи. Микрофон этого ПК сохраняется.",
        apply=function()
            KikitaWoWVoiceDB={}
            copy(normalized,KikitaWoWVoiceDB)
            KikitaWoWVoiceDB.stamp=math.max(time(),(KikitaWoWVoice_State and KikitaWoWVoice_State.stamp or 0)+1,(old and old.stamp or 0)+1)
            KV.LoadSettings();return true
        end,
        rollback=function()
            KikitaWoWVoiceDB=old
            KV.LoadSettings();return true
        end}
end
KikitaAddonsRegistry=KikitaAddonsRegistry or {}
KikitaAddonsRegistry["voice-input"]={addon="KikitaWoWVoiceInput",title="Kikita WoW Voice Input",description="Голосовой ввод в чат",settingsVersion=1,
    open=function()
        if window and window:IsShown() then window:Raise() else KV.OpenSettings() end
    end,exportSettings=KV.ExportSettings,prepareImport=KV.PrepareImport}

panel = CreateFrame("Frame", "KikitaWoWVoiceOptions", UIParent)
panel.name = "Kikita WoW Voice Input"
label(panel, "Kikita WoW Voice Input", 16, -16, "GameFontNormalLarge")
label(panel, "Голосовой ввод в чат. Это же окно открывает команда /kiv", 16, -44, "GameFontHighlightSmall")
button(panel, "Открыть настройки", 180, 16, -68):SetScript("OnClick", function()
	InterfaceOptionsFrame:Hide()
	if not (window and window:IsShown()) then
		KV.OpenSettings()
	end
end)
panel:Hide()
InterfaceOptions_AddCategory(panel)
