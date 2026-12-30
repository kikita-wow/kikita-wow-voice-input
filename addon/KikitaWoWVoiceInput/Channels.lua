local KV = KikitaWoWVoice
local labels = {
    CURRENT = "Текущий чат", SAY = "Сказать", YELL = "Крик", WHISPER = "Шёпот",
    PARTY = "Группа", RAID = "Рейд", RAID_WARNING = "Объявление рейду",
    GUILD = "Гильдия", OFFICER = "Офицеры", BATTLEGROUND = "Поле боя",
}
local order = { "CURRENT", "SAY", "YELL", "WHISPER", "PARTY", "RAID", "RAID_WARNING", "GUILD", "OFFICER", "BATTLEGROUND" }

local function hex(s)
    return (s:gsub(".", function(c) return ("%02X"):format(c:byte()) end))
end
local function unhex(s)
    return (s:gsub("..", function(c) return string.char(tonumber(c, 16)) end))
end
local function encodeKey(key)
    return (key:gsub("%%", "%%25"):gsub(";", "%%3B"):gsub("=", "%%3D"))
end
local function decodeKey(key)
    return (key:gsub("%%3B", ";"):gsub("%%3D", "="):gsub("%%25", "%%"))
end
local function validRoute(route)
    return labels[route] ~= nil or (route:match("^C[0-9A-F]+$") and (#route - 1) % 2 == 0 and #route <= 257)
end
function KV.ValidateBindings(value)
    if type(value) ~= "string" or #value > 4096 then return nil, "Voice: неверные привязки" end
    if value == "" or value == "-" then return true end
    local routes, keys = {}, {}
    for entry in (value .. ";"):gmatch("([^;]*);") do
        local route, encoded = entry:match("^([^=]+)=([^=]+)$")
        local key = encoded and decodeKey(encoded)
        if not route or not validRoute(route) or #key > 64 or key:find("[%z\1-\31]")
            or encoded and encoded:gsub("%%25", ""):gsub("%%3B", ""):gsub("%%3D", ""):find("%%")
            or routes[route] or keys[key] then
            return nil, "Voice: неверная или повторяющаяся привязка"
        end
        routes[route], keys[key] = true, true
    end
    return true
end
function KV.BindingMap(value, key)
    if value == nil or value == "" then return { CURRENT = key or "ALT-CTRL-V" } end
    local map = {}
    if value ~= "-" and KV.ValidateBindings(value) then
        for route, k in value:gmatch("([^=;]+)=([^;]+)") do map[route] = decodeKey(k) end
    end
    return map
end
function KV.EncodeBindings(map)
    local entries = {}
    for route, key in pairs(map) do entries[#entries + 1] = route .. "=" .. encodeKey(key) end
    table.sort(entries)
    return #entries == 0 and "-" or table.concat(entries, ";")
end

local function joined()
    local result = {}
    if not GetChannelList then return result end
    local list = { GetChannelList() }
    -- Старые клиенты возвращают пары, некоторые варианты возвращают ещё флаг.
    -- Проверка номера по имени исключает сдвиг при любом из этих форматов.
    for i = 1, #list - 1 do
        local id, name = list[i], list[i + 1]
        if type(id) == "number" and id > 0 and type(name) == "string" and name ~= "" then
            local actual = GetChannelName and GetChannelName(name)
            if actual == id then result["C" .. hex(name)] = { id = actual, name = name } end
        end
    end
    return result
end
local function available(route)
    if route == "PARTY" then return GetNumPartyMembers and GetNumPartyMembers() > 0 end
    if route == "RAID" then return GetNumRaidMembers and GetNumRaidMembers() > 0 end
    if route == "RAID_WARNING" then
        return GetNumRaidMembers and GetNumRaidMembers() > 0 and ((IsRaidLeader and IsRaidLeader()) or (IsRaidOfficer and IsRaidOfficer()))
    end
    if route == "GUILD" then return IsInGuild and IsInGuild() end
    -- Право писать в офицерский чат проверяет сервер. В 3.3.5 нет отдельного
    -- надёжного API этого права, а право редактировать заметки независимо.
    if route == "OFFICER" then return IsInGuild and IsInGuild() end
    if route == "BATTLEGROUND" then
        if not GetBattlefieldStatus then return false end
        for i = 1, 3 do if GetBattlefieldStatus(i) == "active" then return true end end
        return false
    end
    return true
end
function KV.ChannelReason(route)
    if available(route) then return nil end
    return ({ PARTY = "Нет группы", RAID = "Нет рейда", RAID_WARNING = "Нужны права лидера или помощника",
        GUILD = "Нет гильдии", OFFICER = "Нет гильдии", BATTLEGROUND = "Нет активного поля боя" })[route]
        or "Канал недоступен"
end
function KV.ChannelChoices()
    local out, custom = {}, joined()
    for _, route in ipairs(order) do
        local reason = KV.ChannelReason(route)
        out[#out + 1] = { value = route, label = labels[route], reason = reason }
    end
    local names = {}
    for route in pairs(custom) do names[#names + 1] = route end
    table.sort(names)
    for _, route in ipairs(names) do out[#out + 1] = { value = route, label = custom[route].name } end
    return out
end
function KV.RouteLabel(route)
    if labels[route] then return labels[route] end
    if validRoute(route or "") then return unhex(route:sub(2)) end
    return tostring(route)
end
function KV.ResolveChannel(route)
    if route == "CURRENT" then return nil, "Текущий чат недоступен для прямой отправки." end
    if not validRoute(route or "") or not available(route) then return nil, "Канал недоступен. Сообщение не отправлено." end
    if route == "WHISPER" then
        local target = KV.Settings.whisperTarget
        if not target or target == "" then return nil, "Укажите адресата шёпота в /kiv." end
        return { kind = "WHISPER", target = target, route = route }
    end
    if labels[route] then return { kind = route, route = route } end
    local channel = joined()[route]
    if not channel then return nil, "Вы больше не состоите в этом канале." end
    return { kind = "CHANNEL", target = channel.id, channelName = channel.name, route = route }
end
