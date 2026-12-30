local KV, UI = KikitaWoWVoice, KikitaUI
local window, pages, rows, tab = nil, {}, {}, "channels"
local controls, pendingConflict, loading, dirty, saving = {}, nil, false, false, false
local LANGS = { { "ru", "Русский" }, { "en", "English" }, { "uk", "Українська" } }

local function place(f, p, x, y)
    f:SetPoint("TOPLEFT", p, "TOPLEFT", x, -y)
    return f
end
local function label(p, s, x, y, font)
    return place(UI.Label(p, s, 12, nil, font or "GameFontHighlightSmall"), p, x, y)
end
local function button(p, s, width, x, y, action)
    return place(UI.Button(p, { label = s, width = width, onClick = action }), p, x, y)
end
local function page()
    local p = UI.Frame("Frame", nil, window)
    place(p, window, 20, 108)
    p:SetSize(540, 324)
    return p
end
local function save(field, value)
    if loading or KV.Settings[field] == value then return true end
    local next = {}
    KV.CopySettings(KV.Settings, next)
    next[field] = value
    local checked, err = KV.PrepareImport(next, 2)
    -- Импорт сохраняет локальный микрофон отдельно, проверка здесь не меняет настройки.
    if not checked then
        window.status:SetText(err or "Неверное значение")
        return false
    end
    saving = true
    KV.SaveSettings(next, false)
    saving = false
    dirty = true
    window.banner:Show()
    window.status:SetText("Настройки сохранены в игре")
    return true
end
local function map()
    return KV.BindingMap(KV.Settings.bindings, KV.Settings.key)
end
local function refresh()
    local bindings, choices, seen = map(), KV.ChannelChoices(), {}
    for _, item in ipairs(choices) do seen[item.value] = true end
    local missing = {}
    for route in pairs(bindings) do if not seen[route] then missing[#missing + 1] = route end end
    table.sort(missing)
    for _, route in ipairs(missing) do
        choices[#choices + 1] = { value = route, label = KV.RouteLabel(route), reason = "Вы покинули канал" }
    end
    local count = 0
    for _ in pairs(bindings) do count = count + 1 end
    window.count:SetText("Назначено: " .. count)
    for i, item in ipairs(choices) do
        local row = rows[i]
        if not row then
            local f = UI.Frame("Frame", nil, window.content)
            f:SetSize(508, 44)
            place(f, window.content, 0, (i - 1) * 48)
            row = { frame = f }
            row.name = label(f, "", 0, 2, "GameFontHighlight")
            row.reason = label(f, "", 0, 23)
            row.key = place(UI.Keybind(f, "", function(key)
                local bindings = map()
                local route = row.route
                if not route then return end
                for other, assigned in pairs(bindings) do
                    if assigned == key and other ~= route then
                        window.status:SetText("Клавиша уже назначена: " .. KV.RouteLabel(other))
                        row.key:SetValue(bindings[route] or "")
                        return
                    end
                end
                local action = GetBindingAction and GetBindingAction(key) or ""
                if action ~= "" and pendingConflict ~= route .. ":" .. key .. ":" .. action then
                    pendingConflict = route .. ":" .. key .. ":" .. action
                    window.status:SetText("Занято: " .. action .. ". Повторите назначение для подтверждения.")
                    row.key:SetValue(bindings[route] or "")
                    return
                end
                pendingConflict = nil
                bindings[route] = key ~= "" and key or nil
                local encoded = KV.EncodeBindings(bindings)
                local ok, err = KV.ValidateBindings(encoded)
                if ok and save("bindings", encoded) then
                    window.status:SetText(action ~= "" and ("Voice перехватывает: " .. action) or "Клавиша назначена")
                else
                    window.status:SetText(err or "Не удалось назначить клавишу")
                end
                refresh()
            end, 145), f, 290, 3)
            row.clear = button(f, "Снять", 62, 444, 0, function()
                local bindings = map()
                if row.route then
                    bindings[row.route] = nil
                    if save("bindings", KV.EncodeBindings(bindings)) then refresh() end
                end
            end)
            row.clear:SetPoint("TOPLEFT", f, "TOPLEFT", 445, -3)
            rows[i] = row
        end
        row.route = item.value
        row.name:SetText(item.label)
        row.reason:SetText(item.reason or "")
        row.key:SetValue(bindings[item.value] or "")
        if item.reason then row.key:Disable() else row.key:Enable() end
        if bindings[item.value] then row.clear:Enable() else row.clear:Disable() end
        row.frame:Show()
    end
    for i = #choices + 1, #rows do rows[i].route = nil; rows[i].frame:Hide() end
    window.content:SetSize(508, math.max(260, #choices * 48))
end
local function showTab(value)
    tab = value
    for name, p in pairs(pages) do if name == value then p:Show() else p:Hide() end end
    if window.tabs then window.tabs:SetValue(value) end
    if value == "channels" and window.content then refresh() end
end
local function microphones()
    local items, found = { { value = "", label = "По умолчанию в Windows" } }, KV.Settings.mic == ""
    for _, mic in ipairs(KikitaWoWVoice_State and KikitaWoWVoice_State.mics or {}) do
        items[#items + 1] = { value = mic.id, label = mic.name }
        found = found or mic.id == KV.Settings.mic
    end
    if not found then items[#items + 1] = { value = KV.Settings.mic, label = "Сохранённый микрофон" } end
    return items
end
local function build()
    window = UI.Dialog("KikitaWoWVoiceWindow", "Kikita WoW Voice Input", 600, 530)
    window:Hide()
    label(window, "Настройки голосового ввода", 20, 38, "GameFontNormal")
    window.tabs = place(UI.Segmented(window, {
        { "channels", "Каналы и клавиши" }, { "recording", "Запись" }, { "speech", "Речь" }
    }, tab, showTab, 560), window, 20, 60)
    local p = page()
    pages.channels = p
    label(p, "Каналы и клавиши", 0, 0, "GameFontNormal")
    window.count = label(p, "", 390, 0)
    label(p, "Выберите клавишу для нужного канала.", 0, 20)
    local scroll = place(UI.Scroll(p, 560, 240), p, 0, 44)
    window.scroll = scroll
    window.content = UI.Frame("Frame", nil, scroll.scroll)
    window.content:SetSize(530, 480)
    scroll:SetContent(window.content)
    button(p, "Обновить каналы", 145, 0, 290, function() refresh(); scroll:SyncScroll() end)
    p = page()
    pages.recording = p
    label(p, "Режим записи", 0, 0, "GameFontNormal")
    controls.mode = place(UI.Segmented(p, { { "hold", "Удержание" }, { "toggle", "Переключение" } },
        KV.Settings.mode, function(v) save("mode", v) end, 340), p, 0, 20)
    label(p, "Отпустите клавишу или нажмите её повторно для завершения.", 0, 62)
    controls.auto = place(UI.Check(p, "Отправлять сообщение после распознавания", KV.Settings.autoSend,
        function(v) save("autoSend", v) end), p, 0, 90)
    controls.sound = place(UI.Check(p, "Звуки начала и конца записи", KV.Settings.sounds,
        function(v) save("sounds", v) end), p, 0, 120)
    controls.overlay = place(UI.Check(p, "Показывать живой текст над чатом", KV.Settings.overlay,
        function(v) save("overlay", v) end), p, 0, 150)
    label(p, "Адресат шёпота", 0, 191, "GameFontNormal")
    controls.target = place(UI.Input(p, 320, KV.Settings.whisperTarget, function(v)
        save("whisperTarget", v)
    end), p, 0, 212)
    controls.target.editBox:SetMaxLetters(96)
    label(p, "Только для канала «Шёпот». Для другого мира укажите Имя-Мир.", 0, 250)
    p = page()
    pages.speech = p
    label(p, "Микрофон", 0, 0, "GameFontNormal")
    controls.mic = place(UI.Dropdown(p, 380, KV.Settings.mic, function(v) save("mic", v) end, microphones()), p, 0, 20)
    label(p, "Язык речи", 0, 68, "GameFontNormal")
    controls.lang = place(UI.Segmented(p, LANGS, KV.Settings.lang, function(v) save("lang", v) end, 380), p, 0, 88)
    label(p, "Словарь подсказок", 0, 139, "GameFontNormal")
    controls.words = place(UI.TextArea(p, 530, 100, 100, KV.Settings.words, function(v)
        save("words", v)
    end), p, 0, 159)
    controls.words.editBox:SetMaxLetters(1500)
    label(p, "Слова через запятую или с новой строки.", 0, 269)
    window.status = place(UI.Label(window, "", 12, nil, "GameFontHighlightSmall"), window, 20, 432)
    window.banner = UI.Frame("Frame", nil, window)
    place(window.banner, window, 20, 453)
    window.banner:SetSize(560, 40)
    label(window.banner, "Для передачи программе перезагрузите интерфейс.", 0, 8)
    button(window.banner, "Перезагрузить UI", 150, 410, 0, function()
        for _, row in ipairs(rows) do if row.key.CancelCapture then row.key:CancelCapture() end end
        UI.Reload()
    end)
    window.banner:Hide()
    place(UI.Button(window, { label = "Экспорт", width = 80, onClick = function() KikitaSettingsIO.OpenTransfer(false, "voice-input") end }), window, 20, 479)
    place(UI.Button(window, { label = "Импорт", width = 80, onClick = function() KikitaSettingsIO.OpenTransfer(true, "voice-input") end }), window, 106, 479)
    window:HookScript("OnHide", function()
        for _, row in ipairs(rows) do if row.key.CancelCapture then row.key:CancelCapture() end end
        pendingConflict = nil
    end)
end
local function syncControls()
    loading = true
    controls.mode:SetValue(KV.Settings.mode)
    controls.auto:SetChecked(KV.Settings.autoSend)
    controls.sound:SetChecked(KV.Settings.sounds)
    controls.overlay:SetChecked(KV.Settings.overlay)
    controls.target:SetText(KV.Settings.whisperTarget)
    controls.mic:SetItems(microphones())
    controls.mic:SetValue(KV.Settings.mic)
    controls.lang:SetValue(KV.Settings.lang)
    controls.words.editBox:SetText(KV.Settings.words)
    loading = false
end
function KV.SettingsChanged()
    if not window or saving then return end
    syncControls()
    if tab == "channels" then refresh(); window.scroll:SyncScroll() end
    if window:IsShown() then dirty = true; window.banner:Show() end
end
function KV.OpenSettings()
    if not window then build() end
    if window:IsShown() then window:Raise(); return end
    syncControls()
    window.status:SetText("")
    if dirty then window.banner:Show() else window.banner:Hide() end
    showTab(tab)
    window:Show()
end
if UI.RegisterView then
    UI.RegisterView("voice-input", function()
        KikitaWoWVoiceDB = KikitaWoWVoiceDB or {}
        return KikitaWoWVoiceDB
    end, function()
        if not window or not window:IsShown() then return nil end
        local point, _, relative, x, y = window:GetPoint()
        return { tab = tab, point = point, relative = relative, x = x, y = y,
            scroll = window.scroll and window.scroll.scroll:GetVerticalScroll() or 0 }
    end, function(view)
        KV.OpenSettings()
        if view.point and view.relative then
            window:ClearAllPoints()
            window:SetPoint(view.point, UIParent, view.relative, view.x or 0, view.y or 0)
        end
        if pages[view.tab] then showTab(view.tab) end
        if window.scroll then window.scroll.scroll:SetVerticalScroll(view.scroll or 0); window.scroll:SyncScroll() end
    end)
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
