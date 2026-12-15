//! Text as outlines: a DirectWrite renderer that, instead of filling the
//! glyphs, collects their shapes as Direct2D geometry, so they can be
//! stroked (hollow digits, a dotted date).

use std::{cell::RefCell, rc::Rc};

use windows::Win32::Graphics::{
    Direct2D::{ID2D1Factory1, ID2D1Geometry},
    DirectWrite::{
        DWRITE_GLYPH_RUN, DWRITE_GLYPH_RUN_DESCRIPTION, DWRITE_MATRIX, DWRITE_MEASURING_MODE,
        DWRITE_STRIKETHROUGH, DWRITE_UNDERLINE, IDWriteInlineObject, IDWritePixelSnapping_Impl,
        IDWriteTextRenderer, IDWriteTextRenderer_Impl,
    },
};
use windows_core::{BOOL, IUnknown, Interface, Ref, Result, implement};
use windows_numerics::Matrix3x2;

/// Collects the outline of every glyph run a text layout draws.
#[implement(IDWriteTextRenderer)]
pub struct Outliner {
    factory: ID2D1Factory1,
    shapes: Rc<RefCell<Vec<ID2D1Geometry>>>,
}

impl Outliner {
    fn new(factory: ID2D1Factory1, shapes: Rc<RefCell<Vec<ID2D1Geometry>>>) -> Self {
        Self { factory, shapes }
    }
}

impl IDWritePixelSnapping_Impl for Outliner_Impl {
    fn IsPixelSnappingDisabled(&self, _context: *const core::ffi::c_void) -> Result<BOOL> {
        Ok(true.into())
    }

    fn GetCurrentTransform(
        &self,
        _context: *const core::ffi::c_void,
        transform: *mut DWRITE_MATRIX,
    ) -> Result<()> {
        // SAFETY: DirectWrite hands a writable matrix.
        unsafe {
            transform.write(DWRITE_MATRIX {
                m11: 1.0,
                m12: 0.0,
                m21: 0.0,
                m22: 1.0,
                dx: 0.0,
                dy: 0.0,
            });
        }
        Ok(())
    }

    fn GetPixelsPerDip(&self, _context: *const core::ffi::c_void) -> Result<f32> {
        Ok(1.0)
    }
}

impl IDWriteTextRenderer_Impl for Outliner_Impl {
    fn DrawGlyphRun(
        &self,
        _context: *const core::ffi::c_void,
        x: f32,
        y: f32,
        _mode: DWRITE_MEASURING_MODE,
        run: *const DWRITE_GLYPH_RUN,
        _description: *const DWRITE_GLYPH_RUN_DESCRIPTION,
        _effect: Ref<IUnknown>,
    ) -> Result<()> {
        // SAFETY: DirectWrite passes a valid glyph run for this call; the
        // geometry is built and closed before returning.
        unsafe {
            let run = &*run;
            let Some(face) = run.fontFace.as_ref() else {
                return Ok(());
            };
            let path = self.factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            face.GetGlyphRunOutline(
                run.fontEmSize,
                run.glyphIndices,
                (!run.glyphAdvances.is_null()).then_some(run.glyphAdvances),
                (!run.glyphOffsets.is_null()).then_some(run.glyphOffsets),
                run.glyphCount,
                run.isSideways.as_bool(),
                run.bidiLevel % 2 == 1,
                &sink,
            )?;
            sink.Close()?;
            let moved = self
                .factory
                .CreateTransformedGeometry(&path, &Matrix3x2::translation(x, y))?;
            self.shapes.borrow_mut().push(moved.cast()?);
        }
        Ok(())
    }

    fn DrawUnderline(
        &self,
        _context: *const core::ffi::c_void,
        _x: f32,
        _y: f32,
        _underline: *const DWRITE_UNDERLINE,
        _effect: Ref<IUnknown>,
    ) -> Result<()> {
        Ok(())
    }

    fn DrawStrikethrough(
        &self,
        _context: *const core::ffi::c_void,
        _x: f32,
        _y: f32,
        _strikethrough: *const DWRITE_STRIKETHROUGH,
        _effect: Ref<IUnknown>,
    ) -> Result<()> {
        Ok(())
    }

    fn DrawInlineObject(
        &self,
        _context: *const core::ffi::c_void,
        _x: f32,
        _y: f32,
        _object: Ref<IDWriteInlineObject>,
        _sideways: BOOL,
        _right_to_left: BOOL,
        _effect: Ref<IUnknown>,
    ) -> Result<()> {
        Ok(())
    }
}

/// The outlines of `layout` drawn at `(x, y)`.
pub fn shapes(
    factory: &ID2D1Factory1,
    layout: &windows::Win32::Graphics::DirectWrite::IDWriteTextLayout,
    x: f32,
    y: f32,
) -> Vec<ID2D1Geometry> {
    let shapes = Rc::new(RefCell::new(Vec::new()));
    let outliner: IDWriteTextRenderer = Outliner::new(factory.clone(), shapes.clone()).into();
    // SAFETY: The renderer lives for the call; no drawing context is used.
    if unsafe { layout.Draw(None, &outliner, x, y) }.is_err() {
        return Vec::new();
    }
    shapes.take()
}
