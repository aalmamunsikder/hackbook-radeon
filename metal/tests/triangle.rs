//! A triangle, drawn by our own orders on the made-up card.
use bench::{card::Card, wire::Pc};
use metal::{draw::{self, Look, Pass, Table}, own::{self, Number}, paint::Painter, pictures::{Order, Picture}, side::Side};

fn floats(list: &[f32]) -> Vec<u8> {
    list.iter().flat_map(|x| x.to_le_bytes()).collect()
}

#[test]
fn a_triangle() {
    let log = std::env::var_os("LOG").map(|path| std::fs::File::create(path).unwrap());
    let mut card = Card::new(log).unwrap();
    card.painter = Some(Box::new(Painter::new()));
    let mut side = Side::new(card).unwrap();
    side.space().unwrap().give_to(&mut side.card, 1);
    let mut picture = Picture { format: 80, shape: 2, size: [100, 80, 1], levels: 1, all: 1, layers: 1, samples: 1, order: Order::Flat, at: 0, stencil: 0, row: 0, first: [0; 2], swizzle: [2, 3, 4, 5] };
    picture.at = side.keep(picture.bytes(), 4096).unwrap();
    let pass = Pass { colours: std::array::from_fn(|i| (i == 0).then(|| (picture.clone(), 0, 0))), ..Default::default() };
    let mut orders = side.begin();
    draw::pass(&pass, &mut orders).unwrap();

    // everything grey
    let (all, grey) = (side.from_text(&own::everything()).unwrap(), side.from_text(&own::colours(&[(0, Number::Float)])).unwrap());
    let (mut a, mut b) = (Table::default(), Table::default());
    a.slot(0, side.small(&floats(&[0.0])).unwrap());
    b.slot(0, side.small(&floats(&[0.2, 0.2, 0.2, 1.0])).unwrap());
    let tables = [side.table(&mut a).unwrap(), side.table(&mut b).unwrap()];
    draw::shaders(&all, Some(&grey), tables, 3, &pass, &mut orders).unwrap();
    draw::look(&Look::default(), &pass, &mut orders);
    orders.draw(4, 1, 3);

    // a red, a green and a blue corner, clockwise
    let (vertex, fragment) = own::triangle();
    let (vertex, fragment) = (side.from_text(&vertex).unwrap(), side.from_text(&fragment).unwrap());
    let mut a = Table::default();
    let corners = [-0.8, -0.8, 0.5, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.8, 0.5, 1.0, 0.0, 1.0, 0.0, 1.0, 0.8, -0.8, 0.5, 1.0, 0.0, 0.0, 1.0, 1.0];
    a.slot(0, side.small(&floats(&corners)).unwrap());
    let tables = [side.table(&mut a).unwrap(), side.table(&mut Table::default()).unwrap()];
    draw::shaders(&vertex, Some(&fragment), tables, 3, &pass, &mut orders).unwrap();
    draw::look(&Look { cull: 2, ..Look::default() }, &pass, &mut orders);
    orders.draw(4, 1, 3);
    orders.wait();
    side.run(1, &orders, &Pc::default());

    let pixel = |x: u64, y: u64| -> [u8; 4] { side.read(picture.at + picture.whole().unwrap().place(x as i64, y as i64, 0, 0).unwrap() - picture.at, 4).try_into().unwrap() };
    if let Some(path) = std::env::var_os("PICTURE") {
        let mut file = b"P6 100 80 255\n".to_vec();
        (0..80).for_each(|y| (0..100).for_each(|x| file.extend([2, 1, 0].map(|i| pixel(x, y)[i]))));
        std::fs::write(path, file).unwrap();
    }
    assert_eq!(pixel(0, 0), [51, 51, 51, 255], "the background");
    assert_eq!(pixel(99, 79), [51, 51, 51, 255]);
    let mid = pixel(50, 45);
    assert!(mid[..3].iter().all(|&part| part > 40) && mid[..3].iter().map(|&part| part as u32).sum::<u32>().abs_diff(255) < 4, "all three colours: {mid:?}");
    let [b, g, r, _] = pixel(50, 10);
    assert!(g > 230 && r < 20 && b < 20, "green at the top: {r} {g} {b}");
    let [b, g, r, _] = pixel(13, 71);
    assert!(r > 230 && g < 20 && b < 20, "red at the lower left: {r} {g} {b}");
}

/// Four samples per pixel: each has its place, and the middle of them has the full brightness.
#[test]
fn four_samples() {
    let mut card = Card::new(None).unwrap();
    card.painter = Some(Box::new(Painter::new()));
    let mut side = Side::new(card).unwrap();
    side.space().unwrap().give_to(&mut side.card, 1);
    let one = Picture { format: 80, shape: 2, size: [100, 80, 1], levels: 1, all: 1, layers: 1, samples: 1, order: Order::Flat, at: 0, stencil: 0, row: 0, first: [0; 2], swizzle: [2, 3, 4, 5] };
    let mut four = Picture { shape: 4, samples: 4, order: Order::Squares, ..one.clone() };
    let mut one = one;
    one.at = side.keep(one.bytes(), 4096).unwrap();
    four.at = side.keep(four.bytes(), 65536).unwrap();
    let mut orders = side.begin();
    let all = side.from_text(&own::everything()).unwrap();
    for (target, shader) in [(&four, own::colours(&[(0, Number::Float)])), (&one, own::join(4))] {
        let pass = Pass { colours: std::array::from_fn(|i| (i == 0).then(|| (target.clone(), 0, 0))), ..Default::default() };
        draw::pass(&pass, &mut orders).unwrap();
        let shader = side.from_text(&shader).unwrap();
        let (mut a, mut b) = (Table::default(), Table::default());
        a.slot(0, side.small(&floats(&[0.0])).unwrap());
        b.slot(0, side.small(&floats(&[0.8, 0.4, 0.2, 1.0])).unwrap());
        b.slot(shader::entry::TEXTURES, side.small(&four.words().unwrap().map(u32::to_le_bytes).concat()).unwrap());
        let tables = [side.table(&mut a).unwrap(), side.table(&mut b).unwrap()];
        draw::shaders(&all, Some(&shader), tables, 3, &pass, &mut orders).unwrap();
        draw::look(&Look::default(), &pass, &mut orders);
        orders.draw(4, 1, 3);
        orders.wait();
    }
    side.run(1, &orders, &Pc::default());
    assert_eq!(side.read(one.at + 512 * 40 + 4 * 50, 4), [51, 102, 204, 255]);
}

#[test]
fn our_own_shaders_become_code() {
    let mut side = Side::new(Card::new(None).unwrap()).unwrap();
    for text in [own::join(4), own::smaller(), own::colours(&[(0, Number::Float), (2, Number::Uint)])] {
        side.from_text(&text).unwrap();
    }
}

#[test]
fn a_kernel() {
    let text = "define void @twice(ptr addrspace(1) %all, i32 %i) #0 {
  %far = zext i32 %i to i64
  %p = getelementptr i32, ptr addrspace(1) %all, i64 %far
  %a = load i32, ptr addrspace(1) %p, align 4
  %b = mul i32 %a, 2
  %c = add i32 %b, 7
  store i32 %c, ptr addrspace(1) %p, align 4
  ret void
}
attributes #0 = { nounwind }
!air.kernel = !{!0}
!0 = !{ptr @twice, !1, !2}
!1 = !{}
!2 = !{!3, !4}
!3 = !{i32 0, !\"air.buffer\", !\"air.location_index\", i32 0, i32 1, !\"air.read_write\", !\"air.address_space\", i32 1, !\"air.arg_type_size\", i32 4, !\"air.arg_type_name\", !\"uint\"}
!4 = !{i32 1, !\"air.thread_position_in_grid\", !\"air.arg_type_name\", !\"uint\"}
";
    let log = std::env::var_os("LOG").map(|path| std::fs::File::create(path).unwrap());
    let mut card = Card::new(log).unwrap();
    card.painter = Some(Box::new(Painter::new()));
    let mut side = Side::new(card).unwrap();
    side.space().unwrap().give_to(&mut side.card, 1);
    let kernel = side.from_text(text).unwrap();
    let mut orders = side.begin();
    let numbers = side.small(&5u32.to_le_bytes().repeat(100)).unwrap();
    let mut table = Table::default();
    table.slot(0, numbers);
    table.fact(0, &[32, 1, 1]);
    let table = side.table(&mut table).unwrap();
    draw::kernel(&kernel, table, [32, 1, 1], 0, &mut orders);
    orders.dispatch_threads([70, 1, 1]);
    orders.wait();
    side.run(1, &orders, &Pc::default());
    let all = side.read(numbers, 400).chunks_exact(4).map(|b| b[0]).collect::<Vec<_>>();
    assert_eq!(all, [vec![17; 70], vec![5; 30]].concat());
}
