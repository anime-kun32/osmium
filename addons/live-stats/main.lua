-- A HUD element: a panel on the left of the play screen, and a strip of the latest judgements.

osmium.options.dropdown { key = "corner", label = "Panel position", default = "left",
  options = { { "Left", "left" }, { "Right", "right" } } }
osmium.options.slider { key = "opacity", label = "Panel opacity", min = 10, max = 100, default = 70, integer = true, suffix = "%" }

local colours = { [300] = "#66ccff", [100] = "#88dd44", [50] = "#ffcc22", [0] = "#ff4444" }
local recent = {}

osmium.on("start", function() recent = {} end)

osmium.on("judgement", function(j)
  if j.result < 0 or j.result == 1 then return end -- ticks and slider ends
  table.insert(recent, j.result)
  if #recent > 30 then table.remove(recent, 1) end
end)

osmium.on("frame", function(info)
  local p = info.play
  if not p or info.screen ~= "play" then return end
  local s = info.scale
  local w, h = 130 * s, 108 * s
  local x = osmium.config.get("corner") == "right" and info.width - w - 8 * s or 8 * s
  local y = info.height / 2 - h / 2
  local a = osmium.config.get("opacity") / 100
  osmium.draw.rect(x, y, w, h, "#000000", 0.55 * a)
  local lines = {
    string.format("%.2f%%", p.accuracy * 100),
    string.format("max combo %dx", p.max_combo),
    string.format("300 %d  100 %d", p.n300, p.n100),
    string.format("50 %d  miss %d", p.n50, p.miss),
    string.format("HP %d%%", math.floor(p.hp * 100 + 0.5)),
  }
  for i, l in ipairs(lines) do osmium.draw.text(l, x + 8 * s, y + (4 + (i - 1) * 16) * s, { size = 12 * s, alpha = a, colour = i == 4 and p.miss > 0 and "#ff8888" or nil }) end
  -- the latest judgements, newest on the right
  for i, r in ipairs(recent) do osmium.draw.rect(x + 8 * s + (i - 1) * 3.8 * s, y + h - 10 * s, 3 * s, 6 * s, colours[r], a) end
end)
