-- osu!(lazer)-only mods for osmium!, as an add-on.
-- Switch each one on in Options > Add-ons > Add-on mods; their settings are under "lazer! mods" further down.
-- Plays with any of them on are not submitted or kept as local scores; their replays can be saved (F2 / "Save replay"), with the mods
-- and the settings below in them (each mod's `settings`), and play back with them.

local W, H = 512, 384 -- the osu! playfield

-- Mirror (MR): flips the map horizontally, vertically or both (osu! only)
osmium.options.dropdown { key = "mirror_axis", label = "Mirror: reflection", default = "h",
  options = { { "Horizontal", "h" }, { "Vertical", "v" }, { "Both", "hv" } } }

local function flip(o, fx, fy)
  if fx then o.x = W - o.x end
  if fy then o.y = H - o.y end
  if o.points then
    for _, p in ipairs(o.points) do
      if fx then p[1] = W - p[1] end
      if fy then p[2] = H - p[2] end
    end
  end
end

osmium.mods.register {
  id = "mirror", acronym = "MR", name = "Mirror",
  description = "Flip objects on the chosen axes.",
  settings = { "mirror_axis" },
  beatmap = function(map)
    if map.mode ~= 0 then return end
    local axis = osmium.config.get("mirror_axis")
    for _, o in ipairs(map.objects) do flip(o, axis:find("h") ~= nil, axis:find("v") ~= nil) end
  end,
}

-- Difficulty Adjust (DA): set any of the map's difficulty values
local stats = {
  { key = "cs", field = "CircleSize", label = "Circle size / key count" },
  { key = "ar", field = "ApproachRate", label = "Approach rate" },
  { key = "od", field = "OverallDifficulty", label = "Overall difficulty" },
  { key = "hp", field = "HPDrainRate", label = "HP drain" },
}
for _, s in ipairs(stats) do
  osmium.options.checkbox { key = "da_" .. s.key .. "_on", label = "Difficulty Adjust: change " .. s.label:lower() }
  osmium.options.slider { key = "da_" .. s.key, label = s.label, min = 0, max = 10, default = 5 }
end

osmium.mods.register {
  id = "difficulty_adjust", acronym = "DA", name = "Difficulty Adjust",
  description = "Override a beatmap's difficulty settings.",
  settings = { "da_cs_on", "da_cs", "da_ar_on", "da_ar", "da_od_on", "da_od", "da_hp_on", "da_hp" },
  beatmap = function(map)
    for _, s in ipairs(stats) do
      if osmium.config.get("da_" .. s.key .. "_on") then
        -- (tenths, like lazer's slider)
        local v = math.floor(osmium.config.get("da_" .. s.key) * 10 + 0.5) / 10
        -- older maps have no approach rate: it follows the overall difficulty unless set here
        map.difficulty[s.field] = v
      end
    end
  end,
}

-- Accuracy Challenge (AC): fail when the accuracy drops below a minimum
osmium.options.slider { key = "ac_min", label = "Accuracy Challenge: minimum accuracy", min = 60, max = 100, default = 90, integer = true, suffix = "%" }
osmium.options.dropdown { key = "ac_mode", label = "Accuracy Challenge: accuracy mode", default = "standard",
  options = { { "Standard", "standard" }, { "Maximum achievable", "max" } } }

local total = 0
osmium.mods.register {
  id = "accuracy_challenge", acronym = "AC", name = "Accuracy Challenge",
  description = "Fail if your accuracy drops too low!",
  settings = { "ac_min", "ac_mode" },
  beatmap = function(map) total = #map.objects end,
  frame = function(info)
    local p = info.play
    if not p or p.failed then return end
    local judged = p.n300 + p.n100 + p.n50 + p.miss
    if judged == 0 then return end
    local acc = p.accuracy
    -- maximum achievable (osu!): as if every object still to come were a 300
    if osmium.config.get("ac_mode") == "max" and p.mode == 0 and total > 0 then
      acc = (300 * p.n300 + 100 * p.n100 + 50 * p.n50 + 300 * math.max(0, total - judged)) / (300 * total)
    end
    if acc * 100 < osmium.config.get("ac_min") then osmium.play.fail() end
  end,
}

-- Random (RD): new positions at the same distances, at random angles (osu! only)
osmium.options.slider { key = "rd_angle", label = "Random: angle sharpness", min = 1, max = 10, default = 7, integer = true }

osmium.mods.register {
  id = "random", acronym = "RD", name = "Random",
  description = "It never gets boring!",
  settings = { "rd_angle" },
  beatmap = function(map)
    if map.mode ~= 0 then return end
    local objs = map.objects
    if #objs < 2 then return end
    -- the play's seed: a replay places them the same way again
    math.randomseed(map.seed)
    local spread = osmium.config.get("rd_angle") / 10 * math.pi
    local angle = math.random() * 2 * math.pi
    local px, py = objs[1].x, objs[1].y
    local ox, oy = px, py -- the previous object as the map had it
    for i = 2, #objs do
      local o = objs[i]
      local dist = math.sqrt((o.x - ox) ^ 2 + (o.y - oy) ^ 2)
      ox, oy = o.x, o.y
      angle = angle + (math.random() - 0.5) * spread
      local nx, ny = px + dist * math.cos(angle), py + dist * math.sin(angle)
      -- off the playfield: turn back towards its centre
      if nx < 0 or nx > W or ny < 0 or ny > H then
        angle = math.atan(H / 2 - py, W / 2 - px) + (math.random() - 0.5) * spread / 2
        nx, ny = px + dist * math.cos(angle), py + dist * math.sin(angle)
      end
      nx, ny = math.max(0, math.min(W, nx)), math.max(0, math.min(H, ny))
      local dx, dy = math.floor(nx - o.x + 0.5), math.floor(ny - o.y + 0.5)
      o.x, o.y = o.x + dx, o.y + dy
      if o.points then for _, p in ipairs(o.points) do p[1], p[2] = p[1] + dx, p[2] + dy end end
      if o.kind ~= "spinner" then px, py = o.x, o.y end
    end
  end,
}

-- Cover (CO, osu!mania): hide part of the screen notes come from or go to
osmium.options.slider { key = "co_coverage", label = "Cover: coverage", min = 20, max = 80, default = 50, integer = true, suffix = "%" }
osmium.options.dropdown { key = "co_direction", label = "Cover: direction", default = "sudden",
  options = { { "Sudden (from the top)", "sudden" }, { "Hidden (from the bottom)", "hidden" } } }

osmium.mods.register {
  id = "cover", acronym = "CO", name = "Cover",
  description = "Decrease the playfield's viewing area (osu!mania).",
  settings = { "co_coverage", "co_direction" },
  frame = function(info)
    local p = info.play
    if not p or p.mode ~= 3 or info.screen ~= "play" then return end
    local w, h = info.width, info.height
    local c = osmium.config.get("co_coverage") / 100 * h
    local fade = 0.15 * h
    local top = osmium.config.get("co_direction") == "sudden"
    local y0 = top and 0 or h - c
    osmium.draw.rect(0, top and y0 or y0 + fade, w, c - fade, "#000000", 1)
    -- a soft edge towards the notes
    for i = 0, 15 do
      local y = top and (c - fade + i * fade / 16) or (y0 + i * fade / 16)
      local a = top and (1 - i / 16) or (i / 16)
      osmium.draw.rect(0, y, w, fade / 16 + 1, "#000000", a)
    end
  end,
}
