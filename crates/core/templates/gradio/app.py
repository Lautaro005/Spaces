import os

import gradio as gr

import spaces_api

MODELS = spaces_api.models()


def answer(prompt, model):
    if not model:
        return "No hay modelos permitidos: agregalos en «models» de space.json."
    return spaces_api.chat(model, [{"role": "user", "content": prompt}])


with gr.Blocks(title="{{name}}") as demo:
    gr.Markdown("# {{name}}\n{{description}}")
    model = gr.Dropdown(MODELS, value=MODELS[0] if MODELS else None, label="Modelo")
    prompt = gr.Textbox(label="Pregunta", lines=3)
    out = gr.Markdown()
    gr.Button("Preguntar", variant="primary").click(answer, [prompt, model], out)

if __name__ == "__main__":
    demo.launch(
        server_name="127.0.0.1",
        server_port=int(os.environ.get("PORT", "7860")),
        show_api=True,
    )
