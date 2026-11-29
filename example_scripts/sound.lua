-- title: Sound
-- api:   1
-- desc:  The smallest use of the sound API: keys 1-8 play a scale, = a chord.
-- color: 0xc05746

-- Hold 1-8 to play a C major scale: note_on when the key goes down,
-- note_off when it comes up. Press = for a C major chord: three beeps, one
-- per channel, so they sound together.
--
-- Notes are MIDI numbers: 60 is middle C, and each step is a semitone.

local SCALE = { 60, 62, 64, 65, 67, 69, 71, 72 }

local playing -- the scale note being held, if any

function on_key(key)
    local note = SCALE[tonumber(key)]
    if note then
        note_on(note)
        playing = note
    elseif key == "=" then
        beep(60, 400, 1)
        beep(64, 400, 2)
        beep(67, 400, 3)
    end
end

function on_key_up(key)
    -- Only stop the note if this key is the one still playing.
    if playing and SCALE[tonumber(key)] == playing then
        note_off()
        playing = nil
    end
end

function update()
    clear(0x101820)
    text("Hold 1-8 to play, = for a chord", 160, 100, 5, 0xffffff, "center")
    if playing then
        text("note " .. playing, 160, 150, 8, 0xffed66, "center")
    end
end
