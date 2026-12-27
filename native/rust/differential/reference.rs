//! Exercise the actual editor FBX reader with a centimetre-scale Z-up
//! triangle, two bones and two clusters referring to the root bone.
use ad_import::reference::{body, motion};
use ad_interchange::{sha256, write_mesh};
use std::sync::atomic::AtomicBool;

pub fn compare() -> String {
    let empty = "Unweighted reference vertex or too many influences.";
    let mut accepted = 0;
    let mut rejected = 0;
    for (name, weights, error) in [
        ("duplicates", "1,0.5,2", None),
        ("tiny-only", "1,1e-19,0.5", None),
        ("tiny-mixed", "1e-15,1,1e-19", None),
        ("zero", "1,0,2", Some(empty)),
        ("signed-zero", "1,-0,2", Some(empty)),
        ("negative", "1,-1,2", Some("Invalid FBX weight.")),
    ] {
        let fbx = FBX.replace("ROOT_WEIGHTS", weights);
        for cancel in [false, true] {
            let result = body(fbx.as_bytes(), &AtomicBool::new(cancel));
            let expected = if cancel {
                Some("Reference import cancelled.")
            } else {
                error
            };
            if let Some(message) = expected {
                let err = result.err().expect("expected reference import error");
                assert_eq!(err.detail, message, "{name} cancel={cancel}");
                println!("reference {name} cancel={cancel} {err:?}");
                rejected += 1;
                continue;
            }
            let (mesh, rig) = result.unwrap();
            assert_eq!(rig.0.len(), 2);
            assert_eq!(rig.0[1].parent.unwrap().0, 0);
            assert_eq!(mesh.skin.offsets, [0, 2, 3, 5]);
            let rows = &mesh.skin.influences;
            assert!(rows.iter().map(|w| w.bone.0).eq([0, 1, 0, 0, 1]));
            assert_eq!(rows[2].weight, 1.);
            if name == "duplicates" {
                assert_eq!([rows[0].weight, rows[1].weight], [0.5, 0.5]);
            }
            if name == "tiny-mixed" {
                assert_eq!(rows[3].weight.to_bits(), 1e-19f32.to_bits());
            }
            // ADM1 includes the transformed positions, offsets and f32 weight bits.
            let mut bytes = Vec::new();
            write_mesh(&mut bytes, &mesh).unwrap();
            for bone in &rig.0 {
                for matrix in [bone.bind, bone.inverse_bind] {
                    bytes.extend(
                        matrix
                            .to_cols_array()
                            .into_iter()
                            .flat_map(f64::to_le_bytes),
                    );
                }
            }
            println!("reference {name} {}", sha256(&bytes));
            accepted += 1;
        }
    }
    animation();
    format!(
        "reference FBX {accepted} accepted, {rejected} rejected or cancelled, animation checked"
    )
}

const FBX: &str = r#"; FBX 7.4.0 project file
FBXHeaderExtension:  {
  FBXHeaderVersion: 1003
  FBXVersion: 7400
}
GlobalSettings:  {
  Version: 1000
  Properties70:  {
    P: "UpAxis", "int", "Integer", "",2
    P: "UpAxisSign", "int", "Integer", "",1
    P: "FrontAxis", "int", "Integer", "",1
    P: "FrontAxisSign", "int", "Integer", "",-1
    P: "CoordAxis", "int", "Integer", "",0
    P: "CoordAxisSign", "int", "Integer", "",1
    P: "UnitScaleFactor", "double", "Number", "",1
  }
}
Objects:  {
  Geometry: 1, "Geometry::Panel", "Mesh" {
    Vertices: *9 { a: 0,0,0,100,0,0,0,0,100 }
    PolygonVertexIndex: *3 { a: 0,1,-3 }
    LayerElementUV: 0 {
      Version: 101
      Name: "UVMap"
      MappingInformationType: "ByPolygonVertex"
      ReferenceInformationType: "IndexToDirect"
      UV: *6 { a: 0,0,1,0,0,1 }
      UVIndex: *3 { a: 0,1,2 }
    }
    Layer: 0 {
      Version: 100
      LayerElement: {
        Type: "LayerElementUV"
        TypedIndex: 0
      }
    }
  }
  Model: 2, "Model::Panel", "Mesh" {
    Version: 232
  }
  Model: 3, "Model::Root", "LimbNode" {
    Version: 232
  }
  NodeAttribute: 4, "NodeAttribute::Root", "LimbNode" {
    TypeFlags: "Skeleton"
  }
  Deformer: 5, "Deformer::Skin", "Skin" {
    Version: 101
  }
  Deformer: 6, "SubDeformer::Root", "Cluster" {
    Version: 100
    Indexes: *3 { a: 0,1,2 }
    Weights: *3 { a: ROOT_WEIGHTS }
    Transform: *16 { a: 1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1 }
    TransformLink: *16 { a: 1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1 }
  }
  Model: 7, "Model::Tip", "LimbNode" {
    Version: 232
  }
  NodeAttribute: 8, "NodeAttribute::Tip", "LimbNode" {
    TypeFlags: "Skeleton"
  }
  Deformer: 9, "SubDeformer::Tip", "Cluster" {
    Version: 100
    Indexes: *3 { a: 0,1,2 }
    Weights: *3 { a: 3,0,1 }
    Transform: *16 { a: 1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1 }
    TransformLink: *16 { a: 1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1 }
  }
  Deformer: 10, "SubDeformer::Root_duplicate", "Cluster" {
    Version: 100
    Indexes: *3 { a: 0,1,2 }
    Weights: *3 { a: 2,0,0 }
    Transform: *16 { a: 1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1 }
    TransformLink: *16 { a: 1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1 }
  }
}
Connections:  {
  C: "OO",1,2
  C: "OO",2,0
  C: "OO",3,0
  C: "OO",4,3
  C: "OO",5,1
  C: "OO",6,5
  C: "OO",3,6
  C: "OO",7,3
  C: "OO",8,7
  C: "OO",9,5
  C: "OO",7,9
  C: "OO",10,5
  C: "OO",3,10
}
"#;

// Source scene indices include non-bone nodes. Reverse the palette and
// stretch the translation to cross the page boundary in the second take.
fn animation() {
    let source = FBX.replace("ROOT_WEIGHTS", "1,0.5,2");
    let ready = AtomicBool::new(false);
    let (_, mut rig) = body(source.as_bytes(), &ready).unwrap();
    let data = source
        .replace("Objects:  {", &format!("Objects:  {{{TAKE}"))
        .replace(
            "Connections:  {",
            r#"Connections:  {
  C: "OO",12,11
  C: "OO",13,12
  C: "OP",13,7,"Lcl Translation"
  C: "OP",14,13,"d|X""#,
        );
    let long = data.replace("46186158000", "15795666036000");
    for (reverse, input, frames) in [(false, &data, 25), (true, &long, 8209)] {
        if reverse {
            rig.0.swap(0, 1);
            rig.0[0].parent = Some(ad_domain::BoneId(1));
        }
        let clip = motion(input.as_bytes(), &rig, &ready).unwrap();
        assert_eq!(
            (clip.frames(), clip.bones, clip.rate_num, clip.rate_den),
            (frames, 2, 24, 1)
        );
        let limb = usize::from(!reverse);
        let last = clip.globals.len() - 2;
        assert!(clip.globals[last + limb].w_axis.x > clip.globals[limb].w_axis.x);
        let bytes: Vec<_> = clip
            .globals
            .iter()
            .flat_map(|m| m.to_cols_array().into_iter().flat_map(f64::to_le_bytes))
            .collect();
        println!(
            "animation {reverse} {} {} {} {} {}",
            clip.frames(),
            clip.bones,
            clip.rate_num,
            clip.rate_den,
            sha256(&bytes)
        );
    }
    let stopped = AtomicBool::new(true);
    let check = |file: &str, rig: &ad_domain::Skeleton, expected: &str| {
        let err = motion(file.as_bytes(), rig, &stopped).unwrap_err();
        assert_eq!(err.detail, expected);
        println!("animation {err:?}");
    };
    check(&data, &rig, "Animation import cancelled.");
    check(
        &source,
        &rig,
        "Use a single sequence on the reference skeleton.",
    );
    check(
        &data.replace("46186158000", "461861580000000"),
        &rig,
        "Clip exceeds the preview limit.",
    );
    rig.0[0].parent = None;
    rig.0[1].name = "root".into();
    check(
        &data,
        &rig,
        "The animation hierarchy differs from the reference.",
    );
    rig.0[0].name = "tip".into();
    check(&data, &rig, "Missing bone tip in the sequence.");
}

const TAKE: &str = r#"
  AnimationStack: 11, "AnimStack::Take", "" {
    Properties70: {
      P: "LocalStart", "KTime", "Time", "",0
      P: "LocalStop", "KTime", "Time", "",46186158000
    }
  }
  AnimationLayer: 12, "AnimLayer::Layer", "" {
  }
  AnimationCurveNode: 13, "AnimCurveNode::T", "" {
    Properties70: {
      P: "d|X", "Number", "", "A",0
      P: "d|Y", "Number", "", "A",0
      P: "d|Z", "Number", "", "A",0
    }
  }
  AnimationCurve: 14, "AnimCurve::X", "" {
    Default: 0
    KeyVer: 4008
    KeyTime: *2 { a: 0,46186158000 }
    KeyValueFloat: *2 { a: -7.125,39.75 }
    KeyAttrFlags: *1 { a: 4 }
    KeyAttrDataFloat: *4 { a: 0,0,0,0 }
    KeyAttrRefCount: *1 { a: 2 }
  }
"#;
