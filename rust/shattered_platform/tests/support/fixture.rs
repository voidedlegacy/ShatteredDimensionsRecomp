//! `controls.json` as the macOS app writes it: the output of `InputMapper::save`
//! in `port/input_map.mm` for its defaults, byte for byte. It is a Rust file
//! because the repository's ignore rules leave `.json` out.
#![allow(dead_code)]

pub const V1_DEFAULTS: &str = r#"{
  "bindings" : {
    "cam_down" : [
      {
        "code" : 125,
        "type" : "key"
      },
      null
    ],
    "cam_left" : [
      {
        "code" : 123,
        "type" : "key"
      },
      null
    ],
    "cam_right" : [
      {
        "code" : 124,
        "type" : "key"
      },
      null
    ],
    "cam_up" : [
      {
        "code" : 126,
        "type" : "key"
      },
      null
    ],
    "circle" : [
      {
        "code" : 14,
        "type" : "key"
      },
      {
        "code" : 37,
        "type" : "key"
      }
    ],
    "cross" : [
      {
        "code" : 49,
        "type" : "key"
      },
      null
    ],
    "dpad_down" : [
      {
        "code" : 7,
        "type" : "key"
      },
      {
        "code" : 19,
        "type" : "key"
      }
    ],
    "dpad_left" : [
      {
        "code" : 20,
        "type" : "key"
      },
      null
    ],
    "dpad_right" : [
      {
        "code" : 21,
        "type" : "key"
      },
      null
    ],
    "dpad_up" : [
      {
        "code" : 18,
        "type" : "key"
      },
      null
    ],
    "l1" : [
      {
        "code" : 15,
        "type" : "key"
      },
      null
    ],
    "l2" : [
      {
        "code" : 12,
        "type" : "key"
      },
      {
        "code" : 3,
        "type" : "mouse"
      }
    ],
    "l3" : [
      {
        "code" : 8,
        "type" : "key"
      },
      null
    ],
    "move_back" : [
      {
        "code" : 1,
        "type" : "key"
      },
      null
    ],
    "move_forward" : [
      {
        "code" : 13,
        "type" : "key"
      },
      null
    ],
    "move_left" : [
      {
        "code" : 0,
        "type" : "key"
      },
      null
    ],
    "move_right" : [
      {
        "code" : 2,
        "type" : "key"
      },
      null
    ],
    "r1" : [
      {
        "code" : 3,
        "type" : "key"
      },
      {
        "code" : 4,
        "type" : "mouse"
      }
    ],
    "r2" : [
      {
        "code" : 56,
        "type" : "key"
      },
      null
    ],
    "r3" : [
      {
        "code" : 2,
        "type" : "mouse"
      },
      {
        "code" : 9,
        "type" : "key"
      }
    ],
    "select" : [
      {
        "code" : 48,
        "type" : "key"
      },
      null
    ],
    "square" : [
      {
        "code" : 0,
        "type" : "mouse"
      },
      {
        "code" : 38,
        "type" : "key"
      }
    ],
    "start" : [
      {
        "code" : 53,
        "type" : "key"
      },
      {
        "code" : 36,
        "type" : "key"
      }
    ],
    "triangle" : [
      {
        "code" : 1,
        "type" : "mouse"
      },
      {
        "code" : 40,
        "type" : "key"
      }
    ]
  },
  "invert_y" : false,
  "mouse_sensitivity" : 1,
  "version" : 1
}"#;
