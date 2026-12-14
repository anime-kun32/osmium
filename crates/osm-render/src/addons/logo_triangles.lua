-- osu!(lazer)'s logo animation, as its logo had it until January 2024: triangles of two shades float up inside the logo, faster on
-- every beat and during kiai. Part of every add-on's `osmium` table; the built-in "Logo animation" add-on switches it on.
--
-- osmium.logo.triangles(options) returns a function for osmium.logo.animate. Options (all optional): colour, light, dark (default:
-- the logo's own), scale (of the triangles, 4), amount (of triangles, 1), speed (1).

local function rgb(c)
  if type(c) ~= "string" then return c end
  local n = tonumber(c:match("^#?(%x%x%x%x%x%x)$") or error("bad colour '" .. c .. "'", 3), 16)
  return { n >> 16, n >> 8 & 255, n & 255 }
end

local function linear(v) v = v / 255 return v <= 0.04045 and v / 12.92 or ((v + 0.055) / 1.055) ^ 2.4 end
local function srgb(v) return 255 * (v <= 0.0031308 and v * 12.92 or 1.055 * v ^ (1 / 2.4) - 0.055) end

-- the colour `k` (0..1) of the way from `a` to `b`, in linear light
local function mix(a, b, k)
  local c = {}
  for i = 1, 3 do local x, y = linear(a[i]), linear(b[i]) c[i] = srgb(x + (y - x) * k) end
  return c
end

function osmium.logo.triangles(options)
  local o = options or {}
  local scale, amount, speed = o.scale or 4, o.amount or 1, o.speed or 1
  local colour, light, dark = rgb(o.colour), rgb(o.light), rgb(o.dark)
  -- biggest first, so the smaller ones are drawn on top; x, y: the top corner, 0..1 of the logo
  local parts, velocity = {}, 1

  local function add(logo, anywhere)
    local normal = math.sqrt(-2 * math.log(1 - math.random())) * math.sin(2 * math.pi * (1 - math.random()))
    local p = { scale = math.max(scale * (0.5 + 0.16 * normal), 0.1), y = 1 }
    p.w, p.h = 100 * p.scale, 86.6 * p.scale
    if anywhere then local above = p.h / logo.size p.y = math.random() * (1 + above) - above end
    p.x = math.random()
    p.shade = math.random()
    local i = 1
    while parts[i] and parts[i].scale >= p.scale do i = i + 1 end
    table.insert(parts, i, p)
  end

  local started, shades = false, ""
  return function(logo)
    local size, draw = logo.size, osmium.draw
    -- a beat's push wears off towards the resting speed
    if logo.beat then velocity = velocity + math.min(1, 0.4 + logo.beat_level) * (logo.kiai and 6 or 3) end
    local rest = 0.5 * (logo.playing and (logo.kiai and 4 or 2) or 1)
    velocity = rest + (velocity - rest) * (logo.playing and 0.995 or 0.9) ^ logo.dt

    local count = math.min(6553, size * size * 0.002 / (scale * scale) * amount) // 1
    for _ = #parts + 1, count do add(logo, not started) end
    started = true
    -- the logo can change while they float (an add-on's switched on or off): they take its colours
    local d, l = dark or logo.dark, light or logo.light
    local now = table.concat(d, ",") .. ";" .. table.concat(l, ",")
    for _, p in ipairs(parts) do
      if now ~= shades or not p.colour then p.colour = mix(d, l, p.shade) end
    end
    shades = now

    draw.rect(0, 0, size, size, colour or logo.colour)
    local moved = logo.dt / 1000 * velocity * 50 * speed / (size * scale)
    local alpha, i = logo.alpha ^ 3, 1
    while parts[i] do
      local p = parts[i]
      p.y = p.y - math.max(0.5, p.scale) * moved
      local x, y = p.x * size, p.y * size
      if y + p.h < 0 then
        table.remove(parts, i)
      else
        draw.triangle(x, y, x - p.w / 2, y + p.h, x + p.w / 2, y + p.h, p.colour, alpha)
        i = i + 1
      end
    end
  end
end
