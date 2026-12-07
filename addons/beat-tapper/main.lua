-- An example ruleset (a game mode of its own). Pick it in Options > Add-ons > Add-on rulesets, then play any map from song select.
-- Every hit object becomes a note sliding in from the right; tap Z, X or a mouse button when it reaches the bar.

local notes, score, combo, max_combo, hits, misses, flash = {}, 0, 0, 0, { 0, 0 }, 0, {}
local WINDOW_GREAT, WINDOW_OK, SPEED = 50, 120, 0.6 -- ms, ms, px per ms (at 480 px high)

osmium.rulesets.register {
  id = "tapper", name = "Beat Tapper",

  start = function(map)
    notes, score, combo, max_combo, hits, misses, flash = {}, 0, 0, 0, { 0, 0 }, 0, {}
    for _, o in ipairs(map.objects) do table.insert(notes, { time = o.time, hit = false }) end
  end,

  -- returns true once every note is done
  update = function(t, info)
    local tap = osmium.input.pressed("Z") or osmium.input.pressed("X") or osmium.input.pressed("MouseLeft") or osmium.input.pressed("MouseRight")
    local all_done = true
    for _, n in ipairs(notes) do
      if not n.hit then
        local d = t - n.time
        if tap and math.abs(d) <= WINDOW_OK then
          n.hit, tap = true, false
          local great = math.abs(d) <= WINDOW_GREAT
          hits[great and 1 or 2] = hits[great and 1 or 2] + 1
          combo = combo + 1
          max_combo = math.max(max_combo, combo)
          score = score + (great and 300 or 100) * (1 + combo // 10)
          osmium.sound.play("normal-hitnormal", 0.8)
          flash = { t = t, great = great }
        elseif d > WINDOW_OK then
          n.hit, n.missed = true, true
          misses = misses + 1
          if combo >= 20 then osmium.sound.play("combobreak") end
          combo = 0
        else
          all_done = false
        end
      end
    end
    return all_done
  end,

  draw = function(t, info)
    local w, h, s = info.width, info.height, info.scale
    local lane_y, bar_x = h / 2, 120 * s
    osmium.draw.rect(0, lane_y - 30 * s, w, 60 * s, "#000000", 0.6)
    local glow = flash.t and math.max(0, 1 - (t - flash.t) / 200) or 0
    osmium.draw.rect(bar_x - 3 * s, lane_y - 34 * s, 6 * s, 68 * s, flash.great and "#66ccff" or "#88dd44", 0.5 + 0.5 * glow)
    for _, n in ipairs(notes) do
      if not n.hit then
        local x = bar_x + (n.time - t) * SPEED * s
        if x > w + 40 * s then break end
        osmium.draw.circle(x, lane_y, 22 * s, "#ff66aa", 1)
        osmium.draw.circle(x, lane_y, 16 * s, "#ffffff", 0.9)
      end
    end
    osmium.draw.text(string.format("%08d", score), w - 10 * s, 10 * s, { size = 28 * s, align = "right" })
    osmium.draw.text(combo .. "x", 10 * s, h - 10 * s, { size = 28 * s, valign = "bottom" })
    osmium.draw.text("Esc to quit", w / 2, h - 10 * s, { size = 11 * s, align = "center", valign = "bottom", alpha = 0.6 })
  end,

  -- the result notification (quit: Esc was pressed)
  finish = function(quit)
    if quit then return "Beat Tapper: quit" end
    return string.format("Beat Tapper: %d points, %d great / %d ok / %d miss, max combo %dx", score, hits[1], hits[2], misses, max_combo)
  end,
}
