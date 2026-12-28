//! How fast the made-up card draws: `cargo test --release --test speed -- --ignored --nocapture`.
use bench::{card::Card, wire::Pc};
use metal::{draw::{self, Look, Pass, Table}, own, paint::Painter, pictures::{Order, Picture}, side::Side};
use shader::entry;
use std::time::Instant;

#[test]
#[ignore]
fn how_fast() {
    let mut card = Card::new(None).unwrap();
    card.painter = Some(Box::new(Painter::new()));
    let mut side = Side::new(card).unwrap();
    side.space().unwrap().give_to(&mut side.card, 1);
    let picture = |side: &mut Side| {
        let mut picture = Picture { format: 80, shape: 2, size: [1920, 1080, 1], levels: 1, all: 1, layers: 1, samples: 1, order: Order::Flat, at: 0, stencil: 0, row: 0, first: [0; 2], swizzle: [2, 3, 4, 5] };
        picture.at = side.keep(picture.bytes(), 4096).unwrap();
        picture
    };
    let (from, to) = (picture(&mut side), picture(&mut side));
    let pass = Pass { colours: std::array::from_fn(|i| (i == 0).then(|| (to.clone(), 0, 0))), ..Default::default() };
    for (what, text) in [("one colour", own::colours(&[(0, own::Number::Float)])), ("a picture", own::smaller())] {
        let (all, shader) = (side.from_text(&own::everything()).unwrap(), side.from_text(&text).unwrap());
        let mut orders = side.begin();
        draw::pass(&pass, &mut orders).unwrap();
        let (mut a, mut b) = (Table::default(), Table::default());
        b.slot(0, side.small(&[1f32 / 1920.0, 1.0 / 1080.0, 0.0, 0.0].map(f32::to_le_bytes).concat()).unwrap());
        b.slot(entry::TEXTURES, side.small(&from.words().unwrap().map(u32::to_le_bytes).concat()).unwrap());
        b.slot(entry::SAMPLERS, side.small(&[2 | 2 << 3 | 2 << 6, 0, 1 << 20 | 1 << 22, 0].map(u32::to_le_bytes).concat()).unwrap());
        let tables = [side.table(&mut a).unwrap(), side.table(&mut b).unwrap()];
        draw::shaders(&all, Some(&shader), tables, 3, &pass, &mut orders).unwrap();
        draw::look(&Look::default(), &pass, &mut orders);
        orders.draw(4, 1, 3);
        orders.wait();
        for _ in 0..3 {
            let start = Instant::now();
            side.run(1, &orders, &Pc::default());
            println!("{what}: {} ms", start.elapsed().as_millis());
        }
    }
}
