//! PDFium-independent conversion of PDF text, images and page coordinates.
pub mod art;
pub mod fonts;
pub mod page;
pub mod pixels;
pub mod text;

#[cfg(test)]
mod tests {
    use super::{
        art,
        page::{Frame, Page},
        pixels,
    };
    use serde_json::json;
    #[test]
    fn rejects_invalid_bitmap_extents_before_allocating() {
        assert!(pixels::png(&[], usize::MAX, 2).is_err());
        assert!(pixels::png(&[], 0, 3).is_err());
        assert!(pixels::rgba(&[0; 8], 2, 2, 4, 4).is_none());
        assert!(pixels::rgba(&[0; 8], 1, 2, usize::MAX, 4).is_none());
        assert!(pixels::rgba(&[0; 8], 1, 2, 0, 4).is_none());
        assert_eq!(
            pixels::rgba(&[3, 2, 1, 8, 5, 4, 3, 9], 1, 2, 4, 2),
            Some(vec![1, 2, 3, 255, 3, 4, 5, 255])
        );
    }
    #[test]
    fn transforms_paths_through_form_and_display_coordinates() -> Result<(), serde_json::Error> {
        let matrix = art::compose([2., 0., 0., 2., 5., 10.], [1., 0., 0., 1., 2., 3.]);
        let page: Page = serde_json::from_value(json!({
        "chars":[],"images":[],
        "paths":[{"matrix":matrix,"segments":[[0,0,2,false],[1,1,0,false],[2,2,1,true]],"strokeWidth":0.75,"stroked":true,"clipBox":{"x0":2,"x1":30,"y0":4,"y1":40}}]
        }))?;
        let frame: Frame =
            serde_json::from_value(json!({"width":100,"height":200,"rotation":1,"dx":-2,"dy":-4}))?;
        let (page, _) = page.finish(frame, false, false, false);
        let page = serde_json::to_value(page)?;
        assert_eq!(page.pointer("/paths/0/strokeWidth"), Some(&json!(1.5)));
        assert_eq!(
            page.pointer("/paths/0/subpaths/0/points"),
            Some(&json!([[12., 193.], [14., 191.], [16., 189.]]))
        );
        assert_eq!(
            page.pointer("/paths/0/subpaths/0/lineTo"),
            Some(&json!([false, true, false]))
        );
        assert_eq!(
            page.pointer("/paths/0/subpaths/0/closed"),
            Some(&json!(true))
        );
        assert_eq!(
            page.pointer("/paths/0/subpaths/0/hasCurves"),
            Some(&json!(true))
        );
        Ok(())
    }
    #[test]
    fn retains_hyphen_markers_while_filtering_unmarked_controls() -> Result<(), serde_json::Error> {
        let glyph =
            |hyphen| json!({"code":2,"isHyphen":hyphen,"box":{"x0":1,"x1":2,"y0":3,"y1":4}});
        let page: Page = serde_json::from_value(
            json!({"chars":[glyph(true),glyph(false)],"images":[],"paths":[]}),
        )?;
        let frame: Frame =
            serde_json::from_value(json!({"width":10,"height":20,"rotation":0,"dx":0,"dy":0}))?;
        let (page, _) = page.finish(frame, false, false, false);
        let page = serde_json::to_value(page)?;
        assert_eq!(page.pointer("/chars/0/isHyphen"), Some(&json!(true)));
        assert_eq!(page.pointer("/chars/1"), None);
        Ok(())
    }
}
pub mod background;
