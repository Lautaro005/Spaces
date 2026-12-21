import streamlit as st

import spaces_api

st.set_page_config(page_title="{{name}}")
st.title("{{name}}")
st.caption("{{description}}")

models = spaces_api.models()
model = st.selectbox("Modelo", models) if models else None
prompt = st.text_area("Pregunta")

if st.button("Preguntar", type="primary") and prompt:
    if not model:
        st.warning("No hay modelos permitidos: agregalos en «models» de space.json.")
    else:
        with st.spinner("Pensando…"):
            st.markdown(spaces_api.chat(model, [{"role": "user", "content": prompt}]))
