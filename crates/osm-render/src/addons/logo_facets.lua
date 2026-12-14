-- The animation of osmium!'s own logo: light moving over its small metal facets. Its reflection glides across, pushed on by every
-- beat, a ring of light spreads from the middle on each beat, and single facets glint, more of them the louder the music. Part of
-- every add-on's `osmium` table, used by the built-in "Logo animation" add-on.
--
-- osmium.logo.facets(options) returns a function for osmium.logo.animate. Options (all optional): light (the light's colour),
-- strength (1), speed (of the reflection, 1), glints (how many, 1). It only suits osmium!'s logo (logo.osmium): the facets are its own.

-- the logo's layout, in pixels of its 1080 px image: the face's centre and radius (to its corners before rounding), the facets' size
local IMAGE, CX, CY, RADIUS = 1080, 540.05, 541.14, 498.23
local APOTHEM = RADIUS * 3 ^ 0.5 / 2
local HEIGHT = 3 * APOTHEM / 34
local SIDE = 2 * HEIGHT / 3 ^ 0.5
-- its metal at the top and the bottom, and its reflection: how much brighter, where it is drawn and its half width, across the face
-- (-1..1, along 30 degrees up)
local TOP, BOTTOM = { 112, 129, 152 }, { 46, 60, 80 }
local SHINE, PLACE, WIDTH = 34, -0.25, 0.22
-- the moving reflection: how much brighter, and its way: just off the face, then in again on the other side
local MOVING, FROM, TO = 58, -1.4, 1.4
local RIPPLE_MS, RIPPLE_WIDTH, GLINT_MS = 900, 0.2, 500
-- how often it is drawn (ms) and the most light a facet gets (the logo's text is white)
local EVERY, MOST = 16, 85
-- facets are drawn together where they look the same: in so many steps of light, and of dark for each of so many heights
local LIGHTS, DARKS, HEIGHTS = 40, 8, 12

local function band(d)
  d = d / WIDTH
  return d * d < 6 and math.exp(-d * d) or 0
end

local function facets(size)
  -- the image's pixels in the logo square's units (its disc is 0.942 of the image)
  local k = size / (0.942 * IMAGE)
  local list = {}
  for row = 0, 2 * APOTHEM // HEIGHT do
    local top = row * HEIGHT - APOTHEM
    for i = -14, 14 do
      for down = 0, 1 do
        local x = (i + (row % 2 + down) / 2) * SIDE
        local u, v = x / RADIUS, (top + HEIGHT * (2 - down) / 3) / RADIUS
        if math.abs(u) * 3 ^ 0.5 / 2 + math.abs(v) / 2 < 0.92 then
          local px, py = size / 2 + (CX - IMAGE / 2 + x) * k, size / 2 + (CY - IMAGE / 2 + top) * k
          local apex, base = down == 0 and py or py + HEIGHT * k, down == 0 and py + HEIGHT * k or py
          local across = u * 3 ^ 0.5 / 2 - v / 2
          list[#list + 1] = {
            px, apex, px - SIDE / 2 * k, base, px + SIDE / 2 * k, base,
            still = SHINE * band(across - PLACE), glint = 0, height = (v + 1) / 2 * HEIGHTS // 1,
            grey = TOP[2] + (BOTTOM[2] - TOP[2]) * (v + 1) / 2,
            -- where the light meets it, each a little off as if not quite flat, so that light breaks up over the facets
            across = across + (math.random() - 0.5) * 0.2, out = (u * u + v * v) ^ 0.5 + (math.random() - 0.5) * 0.12,
          }
        end
      end
    end
  end
  return list
end

function osmium.logo.facets(options)
  local o = options or {}
  local light, strength, speed, glints = o.light or { 214, 230, 255 }, o.strength or 1, o.speed or 1, o.glints or 1
  local list, place, push, due, since = nil, PLACE, 0, 0, EVERY
  local ripples = {}
  -- the looks, and the facets that have each now: the lights, then the metal less its reflection
  local looks = {}
  for i = 1, LIGHTS do looks[i] = { colour = light, alpha = i / LIGHTS } end
  for height = 0, HEIGHTS - 1 do
    local c = {}
    for k = 1, 3 do c[k] = TOP[k] + (BOTTOM[k] - TOP[k]) * (height + 0.5) / HEIGHTS - SHINE end
    for i = 1, DARKS do looks[#looks + 1] = { colour = c, alpha = i / DARKS / 2 } end
  end

  return function(logo)
    list = list or facets(logo.size)
    if logo.beat then
      local hit = math.min(1, 0.4 + logo.beat_level)
      push = push + hit * (logo.kiai and 2 or 1)
      table.insert(ripples, { age = 0, light = (logo.kiai and 85 or 60) * hit })
    end
    since = since + logo.dt
    if since < EVERY then return false end
    local dt = since
    since = 0

    push = push * 0.996 ^ dt
    place = place + dt / 1000 * speed * (0.2 + push)
    if place > TO or place < FROM then place = FROM + (place - FROM) % (TO - FROM) end
    for i = #ripples, 1, -1 do
      local r = ripples[i]
      r.age = r.age + dt / RIPPLE_MS
      -- fast at first, slowing down as it gets to the ring
      r.at, r.now = 1.25 * (1 - (1 - r.age) ^ 2), r.light * (1 - r.age)
      if r.age >= 1 then table.remove(ripples, i) end
    end
    due = due + dt / 1000 * glints * (5 + 50 * logo.level * (logo.kiai and 1.6 or 1))
    while due >= 1 do list[math.random(#list)].glint, due = 1, due - 1 end

    for _, look in ipairs(looks) do look.n = 0 end
    -- (hundreds of facets: no more calls per facet than needed)
    local shine, reach, narrow, exp = MOVING * (logo.kiai and 1.4 or 1), WIDTH * 2.45, 1 / WIDTH ^ 2, math.exp
    for _, f in ipairs(list) do
      local still = f.still
      local more, d = -still, f.across - place
      if d < reach and d > -reach then more = more + shine * exp(-d * d * narrow) end
      for _, r in ipairs(ripples) do
        local away = f.out - r.at
        if away < RIPPLE_WIDTH and away > -RIPPLE_WIDTH then
          local near = 1 - (away < 0 and -away or away) / RIPPLE_WIDTH
          more = more + r.now * near * near
        end
      end
      if f.glint > 0 then
        more = more + 70 * math.sin(math.pi * f.glint ^ 2)
        f.glint = f.glint - dt / GLINT_MS
      end
      more = more * strength
      -- over the still logo: lighter by that much, or its own reflection gone by that much
      local at = 0
      if more > 0 then
        if more > MOST then more = MOST end
        at = (more / (235 - f.grey - still) * LIGHTS + 0.5) // 1
        if at > LIGHTS then at = LIGHTS end
      else
        local dark = (-more / (SHINE + still) * 2 * DARKS + 0.5) // 1
        if dark > DARKS then dark = DARKS end
        if dark > 0 then at = LIGHTS + f.height * DARKS + dark end
      end
      if at > 0 then
        local look = looks[at]
        look.n = look.n + 1
        look[look.n] = f
      end
    end
    local triangle = osmium.draw.triangle
    for _, look in ipairs(looks) do
      for i = 1, look.n do
        local f = look[i]
        triangle(f[1], f[2], f[3], f[4], f[5], f[6], look.colour, look.alpha)
      end
    end
  end
end
