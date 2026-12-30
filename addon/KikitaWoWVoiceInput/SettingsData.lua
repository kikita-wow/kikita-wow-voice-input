local KV = KikitaWoWVoice
local defaults = {
    key = "ALT-CTRL-V", mic = "", lang = "ru", words = "",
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
        KV.Print("При загрузке интерфейса найдены данные Voice. Настройки: /kiv")
    else
        KV.Print("Настройки: /kiv. Для записи запустите Voice в Kikita WoW или в отдельной программе.")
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
    if schema ~= 1 and schema ~= 2 then return nil, "Неподдерживаемая схема Voice: " .. tostring(schema) end
    if type(data) ~= "table" then return nil, "Voice: ожидается объект настроек" end
    local normalized = {}
    KV.CopySettings(defaults, normalized)
    for _, field in ipairs(fields) do
        if field ~= "mic" and data[field] ~= nil and (schema == 2 or field == "key" or field == "lang" or field == "words" or field == "autoSend" or field == "sounds") then
            if type(data[field]) ~= type(defaults[field]) then return nil, "Voice: неверный тип " .. field end
            normalized[field] = data[field]
        end
    end
    if normalized.lang ~= "ru" and normalized.lang ~= "en" and normalized.lang ~= "uk" then return nil, "Voice: неизвестный язык" end
    if normalized.mode ~= "hold" and normalized.mode ~= "toggle" then return nil, "Voice: неизвестный режим" end
    if #normalized.words > 1500 or #normalized.key < 1 or #normalized.key > 64 or normalized.key:find("[%z\1-\31]") then
        return nil, "Voice: неверные слова или клавиша"
    end
    if #normalized.whisperTarget > 96 or normalized.whisperTarget:find("[%z\1-\31]") then return nil, "Voice: неверный адресат" end
    if KV.ValidateBindings then
        local ok, err = KV.ValidateBindings(normalized.bindings)
        if not ok then return nil, err end
    end
    normalized.mic = current.mic
    local old = KikitaWoWVoiceDB
    return {
        summary = "Voice: клавиши, каналы, язык и параметры записи. Микрофон этого ПК сохраняется.",
        requiresReload = true,
        apply = function() KV.SaveSettings(normalized, false); return true end,
        rollback = function() KikitaWoWVoiceDB = old; KV.LoadSettings(); return true end,
    }
end
