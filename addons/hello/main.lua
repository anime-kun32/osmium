-- A minimal add-on: a button drawn on the main menu that counts clicks (kept in the add-on's data folder), a setting for it,
-- and a string replaced from strings/all.txt.

osmium.options.checkbox { key = "show_button", label = "Show the Hello button on the main menu", default = true }
osmium.options.button { label = "Say hello", on_click = function() osmium.notify("Hello from an add-on!", "#66ccff") end }

-- the click count survives restarts
local clicks = tonumber(osmium.fs.read_data("clicks.txt") or "0") or 0

local function hovered(x, y, w, h)
  local mx, my = osmium.input.mouse()
  return mx >= x and mx <= x + w and my >= y and my <= y + h
end

osmium.on("frame", function(info)
  if info.screen ~= "menu" or not osmium.config.get("show_button") then return end
  local s = info.scale
  local x, y, w, h = 10 * s, info.height - 60 * s, 120 * s, 24 * s
  local over = hovered(x, y, w, h)
  osmium.draw.rect(x, y, w, h, over and "#ff66aa" or "#cc3377", 0.9)
  osmium.draw.text("Hello (" .. clicks .. ")", x + w / 2, y + h / 2, { size = 13 * s, align = "center", valign = "middle" })
  if over and osmium.input.pressed("MouseLeft") then
    clicks = clicks + 1
    osmium.fs.write_data("clicks.txt", tostring(clicks))
    osmium.sound.play("menuhit")
    osmium.notice("Hello, world! (" .. clicks .. " clicks)")
  end
end)

osmium.on("screen", function(new, old) osmium.log("screen: " .. old .. " -> " .. new) end)
