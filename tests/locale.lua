-- Localisation checks (Lua 5.1): uv run --no-project --with lupa python tests/addon_test.py
local root=(arg and arg[1]) or '.'
local addon=root..'/addon/KikitaWoWVoiceInput/'
local function read(path)
    local file=assert(io.open(addon..path,'rb'),'missing '..path)
    local text=file:read('*a');file:close();return text
end
local files={}
for line in read('KikitaWoWVoiceInput.toc'):gmatch('[^\r\n]+') do
    if not line:find('^#') and line:find('%.lua%s*$') then
        assert(not line:find('/'),'TOC paths use backslashes: '..line)
        files[#files+1]=(line:gsub('\\','/'):gsub('%s+$',''))
    end
end

-- Only the language files and the files without frames of their own are run.
local function environment(locale)
    local env={}
    setmetatable(env,{__index=_G});env._G=env
    env.GetLocale=function() return locale end
    env.KikitaWoWVoice={}
    local ns={}
    for _,file in ipairs(files) do
        if file:find('^Lib/Locale') or file:find('^Locales/') or file=='Channels.lua' or file=='Indicator.lua' then
            local chunk=assert(loadfile(addon..file));setfenv(chunk,env);chunk('KikitaWoWVoiceInput',ns)
        end
    end
    return env,ns
end
local ru,ruNs=environment('ruRU')
local en,enNs=environment('enUS')
local de,deNs=environment('deDE')
assert(ruNs.L('addon.description')~=enNs.L('addon.description'),'ruRU is Russian')
assert(deNs.L('button.reload')=='Reload UI','other clients fall back to English')
assert(ru.KikitaWoWVoice.RouteLabel('GUILD')~=en.KikitaWoWVoice.RouteLabel('GUILD'))
assert(de.KikitaWoWVoice.RouteLabel('GUILD')=='Guild')
assert(de.KikitaWoWVoice.ChannelReason('PARTY')=='Not in a party')
assert(enNs.L('no.such.key')=='no.such.key','unknown key is not an error')
local function holders(value)
    local result={}
    for item in value:gmatch('%%[%d%.]*%a') do result[#result+1]=item end
    return table.concat(result,' ')
end
local function compare(set,label)
    local english,russian=set.languages.enUS.strings,set.languages.ruRU.strings
    for key in pairs(russian) do assert(english[key]~=nil,label..' no English: '..key) end
    for key,value in pairs(english) do
        local other=russian[key]
        assert(other~=nil,label..' no Russian: '..key)
        assert(type(value)==type(other),label..' plural mismatch: '..key)
        local expected=holders(type(value)=='table' and value[1] or value)
        for _,forms in ipairs({value,other}) do
            for _,form in ipairs(type(forms)=='table' and forms or {forms}) do
                assert(holders(form)==expected,label..' placeholders: '..key)
            end
        end
    end
end
compare(en.KikitaLocale.Shared,'shared')
compare(select(2,environment('enUS')).L,'addon')
for _,file in ipairs(files) do
    local code=read(file):gsub('%-%-[^\n]*','')
    -- Speech language names are written in their own language for every client.
    code=code:gsub('KV%.Languages = %b{}','')
    if not file:find('ruRU') and file~='State.lua' then assert(not code:find('[\208-\211][\128-\191]'),'Cyrillic outside language files: '..file) end
    for prefix,key in code:gmatch('%f[%w]([LT])%("([%w%._]+)"%s*[,%)]') do
        local set=prefix=='L' and select(2,environment('enUS')).L or en.KikitaLocale.Shared
        assert(set.languages.enUS.strings[key]~=nil,file..': unknown key '..key)
    end
end
print('PASS: localisation (ruRU, enUS, deDE)')
