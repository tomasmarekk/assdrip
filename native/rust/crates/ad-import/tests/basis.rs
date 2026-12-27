//! Invalid externally supplied meshes must fail without a partial repair.
use ad_domain::{Mesh, VertexId};
use ad_import::{Draft, from_inputs, refresh_basis, reverse_faces};

fn fixture() -> Draft {
    let source = b"v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nv 1 0 1\nv 0 1 1\nf 1 2 3\nf 4 5 6\n";
    from_inputs(
        "panel.obj",
        [("panel.obj".into(), source.as_slice().into())].into(),
    )
    .unwrap()
}

fn rejected(source: &Mesh, target: &mut Mesh, detail: &str) {
    let old = target.clone();
    let error = refresh_basis(source, target).unwrap_err();
    assert_eq!(error.code, "AD_IMPORT");
    assert_eq!(error.detail, detail);
    assert_eq!(*target, old);
}

#[test]
fn failed_rotation_never_commits_the_first_triangle() {
    let source = fixture().mesh;
    let mut target = source.clone();
    target.positions[1].z = 0.25;
    target.positions[5] = target.positions[3];
    rejected(&source, &mut target, "Collapsed triangle");
    target.positions[4] = target.positions[3];
    rejected(&source, &mut target, "Collapsed edge");
    let mut target = source.clone();
    target.positions[1].z = 0.25;
    let mut invalid = source.clone();
    invalid.corners[5].normal = [0.; 3].into();
    rejected(&invalid, &mut target, "Invalid corner normal");
    invalid.corners[5].normal.x = f32::NAN;
    rejected(&invalid, &mut target, "Invalid corner normal");
    invalid.corners.pop();
    rejected(&invalid, &mut target, "Topology changed");
    target.corners.pop();
    rejected(&source, &mut target, "Topology changed");
    let mut target = source.clone();
    target.positions.pop();
    rejected(&source, &mut target, "Topology changed");
    let mut target = source.clone();
    target.corners[5].uv[0].x = f32::INFINITY;
    rejected(&source, &mut target, "Invalid corner UV");
    let mut target = source.clone();
    target.positions[5].y = 1e60;
    rejected(
        &source,
        &mut target,
        "Fitted position exceeds tangent precision",
    );
}

#[test]
fn invalid_late_vertex_id_never_reaches_tangent_generation_or_changes_a_prior_face() {
    let mut mesh = fixture().mesh;
    mesh.faces[1].vertices[2] = VertexId(u32::MAX);
    let source = mesh.clone();
    rejected(&source, &mut mesh, "Topology changed");
    let error = reverse_faces(&mut mesh, &[0, 1]).unwrap_err();
    assert_eq!(error.detail, "Invalid winding repair");
    assert_eq!(mesh, source);
}

#[test]
fn malformed_draft_keeps_provenance_and_attributes_together() {
    let mut draft = fixture();
    draft.mesh.corners[5].sign = 0.;
    let mesh = draft.mesh.clone();
    let topology = draft.topology_hash();
    assert_eq!(draft.reverse_faces(&[0, 1]).unwrap_err().code, "AD_TANGENT");
    assert_eq!(draft.mesh, mesh);
    assert_eq!(draft.topology_hash(), topology);
    let mut draft = fixture();
    draft.source.pop();
    let mesh = draft.mesh.clone();
    let topology = draft.topology_hash();
    assert_eq!(
        draft.reverse_faces(&[0, 1]).unwrap_err().detail,
        "Invalid winding repair"
    );
    assert_eq!(draft.mesh, mesh);
    assert_eq!(draft.topology_hash(), topology);
}
