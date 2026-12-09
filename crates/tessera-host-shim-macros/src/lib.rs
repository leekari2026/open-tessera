//! `#[hostshim::command]` 的占位属性：service crate 不依赖 GUI 框架，
//! daemon 通过分发表调用这些函数。

use proc_macro::TokenStream;

#[proc_macro_attribute]
pub fn command(_attr: TokenStream, item: TokenStream) -> TokenStream {
    item
}
