pub(crate) fn flush(value: &mut f32) {
    if value.is_subnormal() {
        *value = 0.0;
    }
}
