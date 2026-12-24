// name: Vented panel
// about: A panel with rows of round vents that get smaller towards the edges, and rounded corners
// input w = 100 mm : Width
// input h = 60 mm : Height
// input t = 3 mm : Thickness
// input pitch = 9 mm : From vent to vent
// input most = 6 mm : Largest vent

let w = value(w);
let h = value(h);
let pitch = value(pitch);
let most = value(most);
if most >= pitch { throw "the vents would run into each other"; }

let panel = block(w, h, t);
// rounded corners: the four upright edges
fillet(edges(panel).filter(|e| e.start[0] == e.end[0] && e.start[1] == e.end[1]), 6);

let s = sketch("XY");
let vents = 0;
let nx = ((w / 2 - pitch) / pitch).floor().to_int();
let ny = ((h / 2 - pitch) / pitch).floor().to_int();
for i in -nx..=nx {
    for j in -ny..=ny {
        let x = i * pitch;
        let y = j * pitch;
        // 1 in the middle, 0 at the edge
        let r = most / 2 * (1 - 0.7 * max((2 * x / w).abs(), (2 * y / h).abs()));
        s.circle([w / 2 + x, h / 2 + y], r);
        vents += 1;
    }
}
extrude(s, t, "cut", panel);
rename(panel, "Vented panel");
print(`${vents} vents, ${(volume(panel) / (w * h * value(t)) * 100).round()} % of the material left`);
