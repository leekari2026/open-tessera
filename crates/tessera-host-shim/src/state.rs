use std::ops::Deref;

/// 对 `&T` 的透明包装，对应命令参数里的 `State<'_, T>`。
pub struct State<'a, T: ?Sized> {
    value: &'a T,
}

impl<'a, T: ?Sized> State<'a, T> {
    pub fn new(value: &'a T) -> Self {
        Self { value }
    }

    pub fn inner(&self) -> &'a T {
        self.value
    }
}

impl<T: ?Sized> Deref for State<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.value
    }
}

impl<T: ?Sized> Clone for State<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: ?Sized> Copy for State<'_, T> {}
