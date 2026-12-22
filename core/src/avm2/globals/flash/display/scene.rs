use crate::avm2::activation::Activation;
use crate::avm2::function::FunctionArgs;
use crate::avm2::globals::flash::display::movie_clip::labels_in_range;
use crate::avm2::globals::slots::flash_display_scene as scene_slots;
use crate::avm2::object::TObject as _;
use crate::avm2::value::Value;
use crate::avm2::{ArrayObject, Error};

pub fn create_labels<'gc>(
    activation: &mut Activation<'_, 'gc>,
    this: Value<'gc>,
    _args: FunctionArgs<'_, 'gc>,
) -> Result<Value<'gc>, Error<'gc>> {
    let this = this.as_object().unwrap();

    let clip = this
        .get_slot(scene_slots::_LABELS_CLIP)
        .as_object()
        .and_then(|o| o.as_display_object())
        .and_then(|d| d.as_movie_clip());
    let Some(clip) = clip else {
        return Ok(ArrayObject::empty(activation.context).into());
    };

    let start = this
        .get_slot(scene_slots::_LABELS_START)
        .coerce_to_u32(activation)? as u16;
    let length = this
        .get_slot(scene_slots::_NUM_FRAMES)
        .coerce_to_u32(activation)? as u16;

    Ok(labels_in_range(activation, clip, start, length)?.into())
}
