# Owner's play-test bugs

These are bugs the owner found playing the port, written down while Phase 5
is stopped (decision O71). Nothing here is fixed yet. When work resumes, the
streams take these items before anything else on their packages' resume
lists, as O71 (3) says. Each lead is a first guess from the divergence
register, not a diagnosis. The stream that takes an item confirms the cause
against the C++ client before fixing it. When an item is fixed, its pull
request names it here and the row records the fix.

| Item | Reported | What the owner saw | First lead | Package (stream) | State |
| --- | --- | --- | --- | --- | --- |
| PT1 | 2026-12-06 | The bar's close-up of the smoker's hand: the cigarette is drawn and lit, but no smoke rises from it. | D1705: a Gf script's particle effects are not spawned, so the scene scripts' smoke is not drawn. D1705 was moved to P6.8, so taking this item brings that part of it back into Phase 5. The cigarette itself is the scripts' hardpoint connection (D1708, #430). | P5.9 (C) | Logged |
| PT2 | 2026-12-06 | In the bar, clicking the woman standing at the counter (the Mission 1 contact, Juni) shows only a dark close-up of the bar's back wall: wood panels and three bands in a letterbox strip, with black below. Her conversation scene does not appear. | The character's click script runs and moves the camera, but the shot shows neither her nor the bar's view. Check the script's camera (the Gf camera pool, D1705) and the script's character (DEFORMABLE, D1713) against the C++ client's bar run. Mission 1's offer path goes through this click (o1, #604). | P5.9 (C) | Logged |
| PT3 | 2026-12-06 | On the base's navigation bar, pointing at the equipment dealer's icon shows no rollover text naming the room. | D1710: `AddButton` stores the hotspot's tooltip ids in the control, but the bar's rollover text is not shown on hover. Check the other icons on the bar too. | P5.9 (C), the bar's rollover with P5.10 (A) | Logged |
| PT4 | 2026-12-06 | During the launch, the ship leaving the pad is drawn turned 90 degrees. | The launching script's `PlayerShip` compound drives the Gf ship at its `HpMount` offset (D1708, D1430). A 90-degree turn suggests the compound's or the mount's orientation basis has its axes swapped. Compare it with the C++ client's launch. | P5.9 (C), the ship with P5.4b (B) | Logged |
