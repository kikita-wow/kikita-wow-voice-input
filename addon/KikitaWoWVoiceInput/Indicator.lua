local KV = KikitaWoWVoice

function KV.StatusText()
    if KV.ProgramRunning() then return "При загрузке UI: программа подключена" end
    return "При загрузке UI: программа не обнаружена"
end

function KV.BindingHint(key)
    if not key or key == "" then return "Клавиша не назначена" end
    local action = GetBindingAction and GetBindingAction(key)
    if action and action ~= "" then
        return "В игре клавиша занята: " .. action .. ". При записи её перехватит Voice."
    end
    return "Клавиша работает, когда окно игры активно."
end
