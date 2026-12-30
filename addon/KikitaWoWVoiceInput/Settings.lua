local KV, UI = KikitaWoWVoice, KikitaUI
local window, draft, rows, pages, tab, page = nil, {}, {}, {}, "channels", 1
local routes, micItems = {}, {}
local LANGS = { { "ru", "Русский" }, { "en", "English" }, { "uk", "Українська" } }
local function at(frame, x, y)
    frame:SetPoint("TOPLEFT", window, "TOPLEFT", x, -y)
    return frame
end
local function label(parent, text, x, y, font)
    local s = UI.Label(parent, text, 12, nil, font or "GameFontHighlightSmall")
    s:SetPoint("TOPLEFT", parent, "TOPLEFT", x, -y)
    return s
end
local function button(parent, text, width, x, y, action, variant)
    local b = UI.Button(parent, { label = text, width = width, variant = variant, onClick = action })
    b:SetPoint("TOPLEFT", parent, "TOPLEFT", x, -y)
    return b
end
local function place(f, p, x, y)
    f:SetPoint("TOPLEFT", p, "TOPLEFT", x, -y)
    return f
end
local function changed()
    for _, field in ipairs(KV.SettingFields) do
        if draft[field] ~= KV.Settings[field] then return true end
    end
    return false
end
local function updateApply()
    if not window or not window.apply then return end
    if changed() then window.apply:Enable() else window.apply:Disable() end
end
local function bindings()
    return KV.BindingMap(draft.bindings, draft.key)
end
local function setBindings(map)
    local encoded = KV.EncodeBindings(map)
    local ok, err = KV.ValidateBindings(encoded)
    if not ok then window.status:SetText(err); return false end
    draft.bindings = encoded
    if map.CURRENT then draft.key = map.CURRENT end
    updateApply()
    return true
end
local function channelList()
    local out, seen, map = {}, {}, bindings()
    for _, item in ipairs(KV.ChannelChoices()) do
        out[#out + 1] = item
        seen[item.value] = true
    end
    local missing = {}
    for route in pairs(map) do if not seen[route] then missing[#missing + 1] = route end end
    table.sort(missing)
    for _, route in ipairs(missing) do
        out[#out + 1] = { value = route, label = KV.RouteLabel(route) .. " (недоступен)" }
    end
    return out
end
local function refreshRows()
    routes = channelList()
    local count = math.max(1, math.ceil(#routes / #rows))
    page = math.max(1, math.min(page, count))
    local map, n = bindings(), 0
    for _ in pairs(map) do n = n + 1 end
    window.count:SetText("Назначено: " .. n)
    window.pageText:SetText(page .. " / " .. count)
    if page > 1 then window.prev:Enable() else window.prev:Disable() end
    if page < count then window.next:Enable() else window.next:Disable() end
    for i, row in ipairs(rows) do
        local item = routes[(page - 1) * #rows + i]
        row.route = item and item.value
        if item then
            row.name:SetText(item.label)
            row.key:SetValue(map[item.value] or "")
            if map[item.value] then row.clear:Enable() else row.clear:Disable() end
            row.frame:Show()
        else
            row.frame:Hide()
        end
    end
    updateApply()
end
local function showTab(value)
    tab = value
    for name, frame in pairs(pages) do
        if name == value then frame:Show() else frame:Hide() end
    end
    if window.tabs then window.tabs:SetValue(value) end
    if value == "channels" then refreshRows() end
end
local function makePage()
    local f = UI.Frame("Frame", nil, window)
    f:SetPoint("TOPLEFT", window, "TOPLEFT", 20, -84)
    f:SetSize(540, 320)
    return f
end
local function buildChannels()
    local p = makePage()
    pages.channels = p
    label(p, "Каналы и клавиши", 0, 0, "GameFontNormal")
    label(p, "Выберите клавишу для канала. Список содержит доступные каналы игры.", 0, 20)
    window.count = label(p, "", 390, 0)
    for i = 1, 6 do
        local f = UI.Frame("Frame", nil, p)
        place(f, p, 0, 43 + (i - 1) * 36)
        f:SetSize(540, 32)
        local row = { frame = f }
        row.name = label(f, "", 0, 8, "GameFontHighlight")
        row.key = UI.Keybind(f, "", function(key)
            if not row.route then return end
            local map = bindings()
            for route, other in pairs(map) do
                if other == key and route ~= row.route then
                    window.hint:SetText("Клавиша уже назначена: " .. KV.RouteLabel(route))
                    row.key:SetValue(map[row.route] or "")
                    return
                end
            end
            map[row.route] = key ~= "" and key or nil
            if not setBindings(map) then row.key:SetValue(bindings()[row.route] or ""); return end
            window.hint:SetText(KV.BindingHint(key))
            refreshRows()
        end, 205)
        place(row.key, f, 265, 0)
        row.clear = button(f, "Снять", 65, 475, 0, function()
            if row.route then
                local map = bindings()
                map[row.route] = nil
                setBindings(map)
                refreshRows()
            end
        end)
        rows[i] = row
    end
    window.prev = button(p, "‹", 32, 0, 265, function() page = page - 1; refreshRows() end)
    window.pageText = label(p, "", 44, 274)
    window.next = button(p, "›", 32, 96, 265, function() page = page + 1; refreshRows() end)
    button(p, "Обновить каналы", 145, 150, 265, refreshRows)
    window.hint = label(p, "Клавиши перехватываются программой только в активной игре.", 0, 302)
end
local function buildRecording()
    local p = makePage()
    pages.recording = p
    label(p, "Режим записи", 0, 0, "GameFontNormal")
    window.mode = place(UI.Segmented(p, { { "hold", "Удержание" }, { "toggle", "Переключение" } },
        draft.mode, function(v) draft.mode = v; updateApply() end, 340), p, 0, 20)
    label(p, "Отпустите клавишу или нажмите её повторно для завершения.", 0, 62)
    window.auto = place(UI.Check(p, "Отправлять сообщение после распознавания", draft.autoSend,
        function(v) draft.autoSend = v; updateApply() end), p, 0, 90)
    window.sound = place(UI.Check(p, "Звуки начала и конца записи", draft.sounds,
        function(v) draft.sounds = v; updateApply() end), p, 0, 120)
    window.overlay = place(UI.Check(p, "Показывать живой текст над чатом", draft.overlay,
        function(v) draft.overlay = v; updateApply() end), p, 0, 150)
    label(p, "Адресат шёпота", 0, 191, "GameFontNormal")
    window.target = place(UI.Input(p, 320, draft.whisperTarget, function(v)
        draft.whisperTarget = v; updateApply()
    end), p, 0, 212)
    window.target.editBox:SetMaxLetters(96)
    label(p, "Для другого мира укажите Имя-Мир.", 0, 250)
end
local function getMics()
    local items = { { value = "", label = "По умолчанию в Windows" } }
    local found = draft.mic == ""
    for _, mic in ipairs(KikitaWoWVoice_State and KikitaWoWVoice_State.mics or {}) do
        items[#items + 1] = { value = mic.id, label = mic.name }
        found = found or mic.id == draft.mic
    end
    if not found then items[#items + 1] = { value = draft.mic, label = "Выбранный микрофон отключён" } end
    return items
end
local function buildSpeech()
    local p = makePage()
    pages.speech = p
    label(p, "Микрофон", 0, 0, "GameFontNormal")
    window.mic = place(UI.Dropdown(p, 380, draft.mic, function(v) draft.mic = v; updateApply() end, getMics()), p, 0, 20)
    button(p, "Обновить", 110, 395, 20, function()
        if changed() then
            window.speechHint:SetText("Сначала примените изменения.")
        else
            ReloadUI()
        end
    end)
    label(p, "Язык речи", 0, 68, "GameFontNormal")
    window.lang = place(UI.Segmented(p, LANGS, draft.lang, function(v) draft.lang = v; updateApply() end, 380), p, 0, 88)
    label(p, "Слова и замены", 0, 139, "GameFontNormal")
    window.words = place(UI.TextArea(p, 530, 100, 100, draft.words, function(v)
        draft.words = (v:gsub("[, \t]*\n%s*", ", ")); updateApply()
    end), p, 0, 159)
    window.words.editBox:SetMaxLetters(1500)
    label(p, "Через запятую. Для замены: услышанное = нужное слово.", 0, 269)
    window.speechHint = label(p, "", 0, 293)
end
local function build()
    window = UI.Dialog("KikitaWoWVoiceWindow", "Kikita WoW Voice Input", 580, 470)
    window:Hide()
    at(UI.Label(window, "Настройки голосового ввода", 14, nil, "GameFontNormal"), 20, 38)
    window.tabs = at(UI.Segmented(window, {
        { "channels", "Каналы и клавиши" }, { "recording", "Запись" }, { "speech", "Речь" }
    }, tab, showTab, 540), 20, 55)
    buildChannels()
    buildRecording()
    buildSpeech()
    window.status = at(UI.Label(window, "", 12, nil, "GameFontHighlightSmall"), 20, 410)
    at(UI.Button(window, { label = "Экспорт", width = 80, onClick = function() KikitaSettingsIO.OpenTransfer(false, "voice-input") end }), 20, 430)
    at(UI.Button(window, { label = "Импорт", width = 80, onClick = function() KikitaSettingsIO.OpenTransfer(true, "voice-input") end }), 106, 430)
    window.apply = at(UI.Button(window, { label = "Применить", width = 120, variant = "primary", onClick = function()
        local ok, err = KV.ValidateBindings(draft.bindings)
        if not ok then window.status:SetText(err); return end
        if #draft.words > 1500 then window.status:SetText("Словарь превышает 1500 байт."); return end
        if #draft.whisperTarget > 96 or draft.whisperTarget:find("[%z\1-\31]") then
            window.status:SetText("Неверный адресат шёпота."); return
        end
        if changed() then KV.SaveSettings(draft, true) end
    end }), 440, 430)
    window:HookScript("OnHide", function()
        for _, row in ipairs(rows) do if row.key.CancelCapture then row.key:CancelCapture() end end
    end)
end
function KV.OpenSettings()
    if not window then KV.CopySettings(KV.Settings, draft); build() end
    if window:IsShown() then window:Raise(); return end
    KV.CopySettings(KV.Settings, draft)
    window.mode:SetValue(draft.mode)
    window.auto:SetChecked(draft.autoSend)
    window.sound:SetChecked(draft.sounds)
    window.overlay:SetChecked(draft.overlay)
    window.target:SetText(draft.whisperTarget)
    window.mic:SetItems(getMics())
    window.mic:SetValue(draft.mic)
    window.lang:SetValue(draft.lang)
    window.words.editBox:SetText(draft.words)
    window.status:SetText(KV.StatusText())
    window.hint:SetText("Клавиши перехватываются программой только в активной игре.")
    page = 1
    showTab(tab)
    updateApply()
    window:Show()
end
SLASH_KIKITAWOWVOICE1 = "/kiv"
SlashCmdList.KIKITAWOWVOICE = KV.OpenSettings
KikitaAddonsRegistry = KikitaAddonsRegistry or {}
KikitaAddonsRegistry["voice-input"] = {
    addon = "KikitaWoWVoiceInput", title = "Kikita WoW Voice Input", description = "Голосовой ввод в чат",
    settingsVersion = 2, open = KV.OpenSettings, exportSettings = KV.ExportSettings, prepareImport = KV.PrepareImport,
}
local panel = UI.Frame("Frame", "KikitaWoWVoiceOptions", UIParent)
panel.name = "Kikita WoW Voice Input"
label(panel, "Kikita WoW Voice Input", 16, 16, "GameFontNormalLarge")
button(panel, "Открыть настройки", 180, 16, 48, function()
    InterfaceOptionsFrame:Hide()
    KV.OpenSettings()
end)
panel:Hide()
if InterfaceOptions_AddCategory then InterfaceOptions_AddCategory(panel) end
