# Changelog

## v0.5.0 - 2026-12-29

### Features
- **shell:** Add a Spotlight layout
- **shell:** Fade Spotlight's strip out at the screen edges
- **shell:** Let Spotlight's strip go round
- **site:** Name Netlify in the footer instead of its floating badge
- **agent:** Add a sleep timer to the Guide menu
- **osk:** Give the keyboard and PIN pad the launcher's look
- **osk:** Open the keyboard when the controller clicks a text field
- **osk:** Keep the keyboard above the Start menu and Search
- Add Dutch and a language setting (#12)

### Fixes
- **agent:** Give up on a dead art or controller lookup host sooner
- **agent:** Start at sign-in under sofa's own name
- **logon:** Let B close the PIN pad when there is nothing to delete
- Open EA and Ubisoft games from the library (#14)
## v0.4.0 - 2026-12-13

### Features
- **site:** Add privacy, security and legal pages
- **site:** Prerender the home page and add JSON-LD
- **site:** Tighten headers and add security.txt
- **agent:** Give listed games their own exe's icon as a fallback
- **input:** Use the controller mouse in Steam's overlay
- **agent:** Turn other launchers' overlays off, by choice
- **shell:** Open the Desktop layout in a window
- **shell:** Let the details' trailer play its sound
- **agent:** Show a Steam game's achievements in its details
- **agent:** Describe games that are not on Steam from their own store
- **shell:** Add a text size setting
- **shell:** Add a high contrast setting

### Fixes
- **shell:** Close the details of a game that leaves the view
- **shell:** Stop mouse hover, tilt and search focus from lingering
- **site:** Allow netlify's required badge script in the csp

### Performance
- **shell:** Turn off the stage's MSAA above 1440p
- **shell:** Draw case fronts on one shared canvas
## v0.3.0 - 2026-12-07

### Features
- **shell:** Let the focus flow between buttons as a droplet
- **input:** Fit the mouse pointer to the screen, with a size setting
- **shell:** Pick and place the art on a game's disc
## v0.2.0 - 2026-12-07

### Features
- **shell:** Drag through the cases, fade and blur backgrounds
- **site:** Wheel through the demo, still wall, Ko-fi only
- **shell:** Choose which layouts the layout button goes through
- **shell:** Add a Desktop layout with a game list and a flat wall
- **shell:** Open store launchers from within sofa
- **shell:** Add the Rows layout and load cases faster
- **shell:** Hero with trailers on top of the Rows layout

### Fixes
- **tv:** Switch the TV on when the agent starts right after sign-in
- **tv:** Keep a session open so the TV goes off at sleep
- **agent:** Return to full-screen and Steam games from Guide
- **deps:** Update serde_json to 1.0.157
## v0.1.2 - 2026-12-05

### Fixes
- **shell:** Show a screenshot's small copy at once and preload its neighbours
- **shell:** Pause the trailer under panels, fade screenshots in

### Docs
- **site:** Get comfy headline, plainer copy
## v0.1.1 - 2026-12-05

### Features
- **site:** Link Ko-fi for support

### Fixes
- **shell:** Let the mouse set sliders and step values both ways
- **site:** Point the download buttons at the latest release
- **agent:** Skip an update server address that does not answer
- **shell:** Shrink long words on generated covers instead of breaking them

### Docs
- Add Ko-fi funding link
- List the build tools a source build needs
- Add logo header, badges and screenshots to the README
## v0.1.0 - 2026-12-05

### Features
- Initial release
