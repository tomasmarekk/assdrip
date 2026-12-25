import { Button, Spinner } from "@assdrip/ui";
import { invoke } from "@tauri-apps/api/core";
import { ScanLine, TriangleAlert } from "lucide-react";
import { useEffect, useLayoutEffect, useState } from "react";
import type { Viewport } from "./viewport";

type Review = {
  crossings: number;
  inside: number;
  uncertain: number;
  depthMm: number;
  marked: number;
  triangles: number[][];
};

// Key this component by the full request. Changing clearance, fit, body
// or placement must immediately remove both the result and its overlay.
export function FitCheck({
  request,
  view,
}: {
  request: string;
  view: Viewport;
}) {
  const [review, setReview] = useState<Review | null>();
  const [highlight, show] = useState(false);
  useEffect(() => {
    let active = true;
    const timer = setTimeout(() => {
      invoke<Review>("fit_contacts", { request: JSON.parse(request) }).then(
        (result) => {
          if (active) setReview(result);
        },
        () => {
          if (active) setReview(null);
        },
      );
    }, 160);
    return () => {
      active = false;
      clearTimeout(timer);
    };
  }, [request]);
  useLayoutEffect(() => {
    if (highlight && review?.triangles.length)
      return view.showOpenings(review.triangles);
  }, [highlight, review, view]);
  if (review === undefined)
    return (
      <small className="row" role="status">
        <Spinner />
        Checking body clipping…
      </small>
    );
  if (!review)
    return (
      <small role="status">Body check unavailable for this preview.</small>
    );
  const { crossings, inside, depthMm, marked, triangles, uncertain } = review;
  const issues = crossings > 0 || inside > 0;
  return (
    <div className="fitCheck">
      <div role="status" className={issues ? "infoBox caution" : "infoBox"}>
        {issues ? <TriangleAlert /> : <ScanLine />}
        <span>
          {issues ? (
            <>
              <strong>Clipping in this pose</strong>
              <br />
              {crossings.toLocaleString("en")} crossing{" "}
              {crossings === 1 ? "face" : "faces"} ·{" "}
              {inside.toLocaleString("en")} {inside === 1 ? "point" : "points"}{" "}
              inside
              {inside > 0 && <> · up to {depthMm.toFixed(1)} mm deep</>}.
            </>
          ) : (
            <>No body clipping detected in this pose.</>
          )}
          {uncertain > 0 && (
            <>
              {" "}
              {uncertain.toLocaleString("en")}{" "}
              {uncertain === 1 ? "point has" : "points have"} uncertain depth.
            </>
          )}
        </span>
      </div>
      {triangles.length > 0 && (
        <>
          <Button
            size="sm"
            variant="secondary"
            aria-pressed={highlight}
            onPress={() => show(!highlight)}
          >
            <ScanLine />
            {highlight ? "Hide clipping" : "Show clipping"}
          </Button>
          {highlight && (
            <small>
              Orange marks {marked * 3 > triangles.length ? "a sample of " : ""}
              the affected faces, including those behind the body.
            </small>
          )}
        </>
      )}
    </div>
  );
}
