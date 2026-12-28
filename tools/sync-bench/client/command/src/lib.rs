use proc_macro::TokenStream;

/// The function as it is: nobody calls it from a webview here.
#[proc_macro_attribute]
pub fn command(_: TokenStream, item: TokenStream) -> TokenStream {
    item
}
