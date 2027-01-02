local KV = KikitaWoWVoice
local _, ns = ...
local L = ns.L
-- Коды совпадают с src/models.json, это сверяет тест. Названия на самих языках; č шрифт
-- меню игры не показывает, поэтому чешский и словацкий записаны без неё.
KV.Languages = {
    { "en", "English" },
    { "ru", "Русский" },
    { "uk", "Українська" },
    { "es", "Español" },
    { "it", "Italiano" },
    { "pt", "Português" },
    { "pl", "Polski" },
    { "cs", "Cestina" },
    { "sk", "Slovencina" },
}
local function supported(code)
    for _, language in ipairs(KV.Languages) do
        if language[1] == code then return true end
    end
    return false
end
-- Пока программа не передала свой выбор, берётся язык клиента, иначе английский.
local client = GetLocale and GetLocale():sub(1, 2)
local defaults = {
    key = "ALT-CTRL-V", mic = "", lang = supported(client) and client or "en", words = "",
    autoSend = true, sounds = true, overlay = true, mode = "hold",
    bindings = "", whisperTarget = "",
}
local fields = { "key", "mic", "lang", "words", "autoSend", "sounds", "overlay", "mode", "bindings", "whisperTarget" }
local current = {}
local programAtLoad
KV.Settings = current
KV.Defaults = defaults
KV.SettingFields = fields

function KV.CopySettings(from, to)
    for _, field in ipairs(fields) do
        local v = from and from[field]
        if v == nil then v = defaults[field] end
        to[field] = v
    end
end

function KV.LoadSettings()
    local state, saved = KikitaWoWVoice_State, KikitaWoWVoiceDB
    if programAtLoad == nil then
        programAtLoad = state and state.written and math.abs(time() - state.written) < 120 or false
    end
    if saved and saved.stamp and saved.stamp > (state and state.stamp or 0) then
        KV.CopySettings(saved, current)
    else
        KV.CopySettings(state, current)
    end
    if KV.SettingsChanged then KV.SettingsChanged() end
end

function KV.ProgramRunning()
    -- Lua видит State.lua только при загрузке интерфейса.
    return programAtLoad
end

function KV.Greet()
    if KV.ProgramRunning() then
        KV.Print(L("greet.found"))
    else
        KV.Print(L("greet.missing"))
    end
end

function KV.SaveSettings(values, reload)
    local state = KikitaWoWVoice_State
    local old = KikitaWoWVoiceDB
    local saved = { stamp = math.max(time(), (state and state.stamp or 0) + 1, (old and old.stamp or 0) + 1) }
    KV.CopySettings(values, saved)
    KikitaWoWVoiceDB = saved
    KV.LoadSettings()
    if reload then ReloadUI() end
end

function KV.ExportSettings()
    local out = {}
    for _, field in ipairs(fields) do
        if field ~= "mic" then out[field] = current[field] end
    end
    return out
end

function KV.PrepareImport(data, schema)
    if schema ~= 1 and schema ~= 2 then return nil, L("import.schema", tostring(schema)) end
    if type(data) ~= "table" then return nil, L("import.object") end
    local normalized = {}
    KV.CopySettings(defaults, normalized)
    for _, field in ipairs(fields) do
        if field ~= "mic" and data[field] ~= nil and (schema == 2 or field == "key" or field == "lang" or field == "words" or field == "autoSend" or field == "sounds") then
            if type(data[field]) ~= type(defaults[field]) then return nil, L("import.type", field) end
            normalized[field] = data[field]
        end
    end
    -- Уже выбранный язык из более новой программы остаётся допустимым.
    if not supported(normalized.lang) and normalized.lang ~= current.lang then
        return nil, L("import.language", normalized.lang)
    end
    if normalized.mode ~= "hold" and normalized.mode ~= "toggle" then return nil, L("import.mode") end
    if #normalized.words > 1500 or #normalized.key < 1 or #normalized.key > 64 or normalized.key:find("[%z\1-\31]") then
        return nil, L("import.values")
    end
    if #normalized.whisperTarget > 96 or normalized.whisperTarget:find("[%z\1-\31]") then return nil, L("import.target") end
    if KV.ValidateBindings then
        local ok, err = KV.ValidateBindings(normalized.bindings)
        if not ok then return nil, err end
    end
    normalized.mic = current.mic
    local old = KikitaWoWVoiceDB
    return {
        summary = L("import.summary"),
        requiresReload = true,
        apply = function() KV.SaveSettings(normalized, false); return true end,
        rollback = function() KikitaWoWVoiceDB = old; KV.LoadSettings(); return true end,
    }
end
