use super::*;

const ID: &str = "0123456789abcdef0123456789abcdef";
const KEEP: Duration = Duration::from_secs(120);

fn service() -> Service {
    Service::new(
        &Identity::new(ID, "Living room", 23976, false),
        &["192.168.1.10".parse().expect("ip")],
    )
}

/// A question packet: `(name, kind, class)` each.
fn packet(questions: &[(&Name, u16, u16)]) -> Vec<u8> {
    let mut out = Vec::new();
    for value in [7, 0, questions.len() as u16, 0, 0, 0] {
        put(&mut out, value);
    }
    for (name, kind, class) in questions {
        out.extend_from_slice(name);
        put(&mut out, *kind);
        put(&mut out, *class);
    }
    out
}

fn asks(packet: &[u8]) -> bool {
    service().question(packet, KEEP).is_some()
}

#[test]
fn questions_for_this_server_are_seen() {
    let own = service();
    for (name, kind) in [
        (&own.service, PTR),
        (&own.service, ANY),
        (&own.instance, SRV),
        (&own.instance, TXT),
        (&own.host, A),
        (&own.host, AAAA),
    ] {
        assert!(asks(&packet(&[(name, kind, IN)])), "{kind}");
        assert!(asks(&packet(&[(name, kind, IN | TOP_BIT)])), "{kind}");
    }
    assert!(asks(&packet(&[(
        &name(&["_KOWNIP", "_tcp", "Local"]),
        PTR,
        IN
    )])));
    let other = name(&["_airplay", "_tcp", "local"]);
    assert!(!asks(&packet(&[(&other, PTR, IN)])));
    assert!(!asks(&packet(&[(&own.service, A, IN)])));
    assert!(!asks(&packet(&[(&own.service, PTR, 3)])));
    assert!(!asks(&packet(&[])));
    // Ours is the second of two, and its name ends in the first one's.
    let mut two = packet(&[(&other, PTR, IN), (&other, PTR, IN)]);
    let at = 12 + other.len() + 4;
    two.truncate(at);
    two.extend_from_slice(b"\x07_kownip\xc0");
    two.push(12 + 9);
    put(&mut two, PTR);
    put(&mut two, IN);
    let question = service().question(&two, KEEP).expect("compressed");
    assert_eq!(question.name, own.service);
}

#[test]
fn answers_of_other_devices_are_not_questions() {
    let own = service();
    let mut answer = own.answer(KEEP);
    assert!(!asks(&answer));
    answer[2] = 0;
    assert!(!asks(&answer), "no question in it");
}

#[test]
fn an_asker_that_has_the_answer_gets_none() {
    let own = service();
    let known = |left: u32| {
        let mut out = packet(&[(&own.service, PTR, IN)]);
        out[7] = 1;
        out.extend_from_slice(&own.service);
        put(&mut out, PTR);
        put(&mut out, IN);
        out.extend_from_slice(&left.to_be_bytes());
        put(&mut out, own.instance.len() as u16);
        out.extend_from_slice(&own.instance);
        out
    };
    assert!(!asks(&known(120)));
    assert!(!asks(&known(60)));
    assert!(asks(&known(59)), "it runs out soon");
    let mut other = known(120);
    let last = other.len() - 25;
    other[last] ^= 1;
    assert!(asks(&other), "another server's record");
}

/// The answer, record by record.
#[test]
fn the_answer_holds_every_record() {
    let own = service();
    let answer = own.answer(KEEP);
    let mut reader = Reader {
        packet: &answer,
        at: 0,
    };
    let header: Vec<u16> = (0..6).map(|_| reader.u16().expect("header")).collect();
    assert_eq!(header, [0, 0x8400, 0, 4, 0, 0]);
    let mut seen = Vec::new();
    while reader.at < answer.len() {
        let name = reader.name().expect("name").bytes().to_vec();
        let (kind, class) = (reader.u16().expect("kind"), reader.u16().expect("class"));
        assert_eq!(reader.take(4).expect("ttl"), 120u32.to_be_bytes());
        let len = usize::from(reader.u16().expect("len"));
        seen.push((name, kind, class, reader.take(len).expect("data").to_vec()));
    }
    let mut target = vec![0, 0, 0, 0, 0x5d, 0xa8];
    target.extend_from_slice(&own.host);
    let text = format!("\x23id={ID}\x10name=Living room\x03v=1\x07https=0");
    let once = IN | TOP_BIT;
    assert_eq!(
        seen,
        [
            (own.service.clone(), PTR, IN, own.instance.clone()),
            (own.instance.clone(), SRV, once, target),
            (own.instance.clone(), TXT, once, text.into_bytes()),
            (own.host.clone(), A, once, vec![192, 168, 1, 10]),
        ]
    );
}

#[test]
fn a_simple_resolver_gets_its_question_back() {
    let own = service();
    let question = own
        .question(&packet(&[(&own.service, PTR, IN)]), KEEP)
        .expect("question");
    let answer = own.simple_answer(&question);
    let mut reader = Reader {
        packet: &answer,
        at: 0,
    };
    let header: Vec<u16> = (0..6).map(|_| reader.u16().expect("header")).collect();
    assert_eq!(header, [7, 0x8400, 1, 4, 0, 0]);
    assert!(reader.name().expect("name").is(&own.service));
    assert_eq!((reader.u16(), reader.u16()), (Some(PTR), Some(IN)));
}

#[test]
fn names_that_jump_in_circles_end() {
    let start = [0, 7, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for name in [
        // To itself, to a later place, and past the end.
        &[0xc0, 12][..],
        &[0xc0, 14, 0xc0, 12],
        &[0xc0, 200],
        // A label that goes on to its own start.
        &[1, b'a', 0xc0, 12],
        &[0xc0],
        &[63, b'a'],
        &[0x40, b'a'],
    ] {
        let packet = [&start[..], name].concat();
        let mut reader = Reader {
            packet: &packet,
            at: 12,
        };
        assert!(reader.name().is_none(), "{name:?}");
        assert!(!asks(&packet));
    }
}

#[test]
fn broken_packets_do_not_panic() {
    let own = service();
    let mut whole = packet(&[(&own.service, PTR, IN), (&own.host, A, IN)]);
    whole[7] = 4;
    whole.extend_from_slice(&own.answer(KEEP)[12..]);
    let mut random = crate::tests::Random::new(2);
    for _ in 0..200_000 {
        if let Some(question) = own.question(&random.broken(&whole), KEEP) {
            own.simple_answer(&question);
        }
    }
}
