local KV = KikitaWoWVoice
local _, ns = ...
local L = ns.L

function KV.StatusText()
    if KV.ProgramRunning() then return L("status.connected") end
    return L("status.missing")
end

function KV.BindingHint(key)
    if not key or key == "" then return L("hint.noKey") end
    local action = GetBindingAction and GetBindingAction(key)
    if action and action ~= "" then
        return L("hint.used", action)
    end
    return L("hint.works")
end
