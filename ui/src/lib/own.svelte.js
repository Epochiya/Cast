// The user's own styles and the wheel, as the engine side keeps them (crates/cast-app/src/styles.rs).
export const own = $state({ styles: [], wheel: ['my-mic', 'podcast', 'gaming'] });
export const setOwn = (s) => Object.assign(own, s);
export const isOwn = (id) => /^style-/.test(id ?? '');
