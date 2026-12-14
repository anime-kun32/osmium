-- The animation of osmium!'s own logo: light moving over its small metal facets. Its reflection glides across, pushed on by every
-- beat, single facets glint, more of them the louder the music, and a light follows the mouse while it moves over the logo. Part of
-- every add-on's `osmium` table, used by the "Animated cookie" option.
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
local GLINT_MS = 500
-- the mouse's light: how much brighter, and how far it reaches (of the logo square's size)
local MOUSE, MOUSE_REACH = 150, 0.062
-- how often it is drawn (ms) and the most light a facet gets, but for the mouse's (the logo's text is white)
local EVERY, MOST = 16, 85
-- facets are drawn together where they look the same: in so many steps of light, and of dark for each of so many heights
-- (about one of the screen's 255 each: coarser steps flicker, every facet jumping on its own as the light glides)
local LIGHTS, DARKS, HEIGHTS = 160, 40, 12

local function band(d)
  d = d / WIDTH
  return d * d < 6 and math.exp(-d * d) or 0
end

-- whether a place in the logo square is on the face
local function on_face(x, y, size)
  local k = 0.942 * IMAGE / size / RADIUS
  local u, v = math.abs((x - size / 2) * k - (CX - IMAGE / 2) / RADIUS), math.abs((y - size / 2) * k - (CY - IMAGE / 2) / RADIUS)
  return u * 3 ^ 0.5 / 2 + v / 2 < 0.87 and v < 0.87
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
            across = across + (math.random() - 0.5) * 0.2, x = px, y = (apex + base) / 2, tilt = 0.8 + math.random() * 0.5,
            -- how much of the mouse's light it throws back: neighbours differ, so the light shimmers as it moves over them
            gleam = 0.25 + math.random() * 0.75,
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
  -- the mouse's light: whether the mouse moved since the last drawing, for how long (ms) it hasn't, where it last did, how lit (0..1)
  local moved, still, mx, my, glow = false, 1000, 0, 0, 0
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
    if logo.beat then push = push + math.min(1, 0.4 + logo.beat_level) * (logo.kiai and 2 or 1) end
    moved = moved or logo.mouse_moved
    since = since + logo.dt
    if since < EVERY then return false end
    local dt = since
    since = 0

    push = push * 0.996 ^ dt
    place = place + dt / 1000 * speed * (0.2 + push)
    if place > TO or place < FROM then place = FROM + (place - FROM) % (TO - FROM) end
    due = due + dt / 1000 * glints * (0.4 + 4 * logo.level * (logo.kiai and 1.6 or 1))
    while due >= 1 do list[math.random(#list)].glint, due = 1, due - 1 end

    for _, look in ipairs(looks) do look.n = 0 end
    -- (hundreds of facets: no more calls per facet than needed)
    local shine, reach, narrow, exp = MOVING * (logo.kiai and 1.4 or 1), WIDTH * 2.45, 1 / WIDTH ^ 2, math.exp
    -- it is on the mouse while that moves; once it stops or leaves the face, the light fades where it is (not under the ring, unseen)
    -- (the cursor on screen: the logo pulses under a stopped one)
    if moved and logo.mouse_x and on_face(logo.mouse_x, logo.mouse_y, logo.size) then
      still, mx, my = 0, logo.mouse_x, logo.mouse_y
    else
      still = still + dt
    end
    moved = false
    local lit = still < 100
    glow = glow + ((lit and 1 or 0) - glow) * (1 - (lit and 0.975 or 0.994) ^ dt)
    local size = (logo.size * MOUSE_REACH) ^ 2
    for _, f in ipairs(list) do
      local still = f.still
      local more, most, d = -still, MOST, f.across - place
      if d < reach and d > -reach then more = more + shine * exp(-d * d * narrow) end
      if f.glint > 0 then
        more = more + 70 * math.sin(math.pi * f.glint ^ 2)
        f.glint = f.glint - dt / GLINT_MS
      end
      if glow > 0.01 then
        local x, y = f.x - mx, f.y - my
        local near = 1 - (x * x + y * y) * f.tilt / size
        if near > 0 then more, most = more + MOUSE * glow * near * f.gleam, MOUSE end
      end
      more = more * strength
      -- over the still logo: lighter by that much, or its own reflection gone by that much
      local at = 0
      if more > 0 then
        if more > most then more = most end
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
