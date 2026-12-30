"""Writes tiny stand-ins with the same inputs and outputs as the SAM 3 files, so the code
around the model can be tested without the model, whose license keeps it out of this repo.
They call anything red the object. Needs: pip install onnx"""
import os
import numpy as np
import onnx
from onnx import TensorProto as T, helper as h, numpy_helper as n

here = os.path.join(os.path.dirname(os.path.abspath(__file__)), "sam3")


def save(name, nodes, inputs, outputs, consts=()):
    vi = lambda x: h.make_tensor_value_info(x[0], x[1], x[2])
    g = h.make_graph(nodes, name, list(map(vi, inputs)), list(map(vi, outputs)), [n.from_array(v, k) for k, v in consts])
    m = h.make_model(g, opset_imports=[h.make_opsetid("", 17)], ir_version=8)
    onnx.checker.check_model(m)
    onnx.save(m, os.path.join(here, name + "_int8.onnx"))


sizes = [288, 144, 72, 36]
nodes = [h.make_node("Split", ["pixel_values"], ["r", "g", "b"], axis=1), h.make_node("Sub", ["r", "g"], ["d"])]
for i, s in enumerate(sizes):
    nodes += [h.make_node("Resize", ["d", "", "", f"s{i}"], [f"fpn_hidden_state_{i}"], mode="nearest"), h.make_node("Identity", [f"fpn_hidden_state_{i}"], [f"fpn_position_encoding_{i}"])]
save("vision_encoder", nodes, [("pixel_values", T.FLOAT, [1, 3, 1008, 1008])], [(f"fpn_{k}_{i}", T.FLOAT, [1, 1, s, s]) for k in ("hidden_state", "position_encoding") for i, s in enumerate(sizes)], [(f"s{i}", np.array([1, 1, s, s], np.int64)) for i, s in enumerate(sizes)])
save("text_encoder", [h.make_node("Mul", ["input_ids", "attention_mask"], ["m"]), h.make_node("Cast", ["m"], ["f"], to=T.FLOAT), h.make_node("Unsqueeze", ["f", "axis"], ["text_features"])], [("input_ids", T.INT64, [1, 32]), ("attention_mask", T.INT64, [1, 32])], [("text_features", T.FLOAT, [1, 32, 1])], [("axis", np.array([2], np.int64))])
# Sure of its first answer only when the first word is number 5 ("red" in the test's words).
save(
    "decoder",
    [
        h.make_node("Gather", ["text_features", "one"], ["w"], axis=1), h.make_node("ReduceSum", ["w"], ["ws"], keepdims=0),
        h.make_node("Sub", ["ws", "five"], ["a"]), h.make_node("Abs", ["a"], ["b"]), h.make_node("Sub", ["three", "b"], ["c"]), h.make_node("Concat", ["c", "minus"], ["l"], axis=0),
        h.make_node("Unsqueeze", ["l", "zero"], ["pred_logits"]),
        h.make_node("Sub", ["fpn_hidden_state_0", "half"], ["m0"]), h.make_node("Neg", ["m0"], ["m1"]), h.make_node("Concat", ["m0", "m1"], ["pred_masks"], axis=1),
        h.make_node("Constant", [], ["pred_boxes"], value=n.from_array(np.zeros((1, 2, 4), np.float32))),
        h.make_node("Identity", ["attention_mask"], ["_a"]), h.make_node("Identity", ["fpn_hidden_state_1"], ["_b"]), h.make_node("Identity", ["fpn_hidden_state_2"], ["_c"]), h.make_node("Identity", ["fpn_position_encoding_2"], ["_d"]),
    ],
    [("fpn_hidden_state_0", T.FLOAT, [1, 1, 288, 288]), ("fpn_hidden_state_1", T.FLOAT, [1, 1, 144, 144]), ("fpn_hidden_state_2", T.FLOAT, [1, 1, 72, 72]), ("fpn_position_encoding_2", T.FLOAT, [1, 1, 72, 72]), ("text_features", T.FLOAT, [1, 32, 1]), ("attention_mask", T.INT64, [1, 32])],
    [("pred_masks", T.FLOAT, [1, 2, 288, 288]), ("pred_boxes", T.FLOAT, [1, 2, 4]), ("pred_logits", T.FLOAT, [1, 2])],
    [("one", np.array([1], np.int64)), ("zero", np.array([0], np.int64)), ("five", np.array([5], np.float32)), ("three", np.array([3], np.float32)), ("minus", np.array([-3], np.float32)), ("half", np.array(0.5, np.float32))],
)
open(os.path.join(here, "tokenizer.json"), "w").write('{"model":{"vocab":{"<|startoftext|>":100,"<|endoftext|>":101,"r":1,"e":2,"d</w>":3,"re":4,"red</w>":5,"m":6,"u":7,"g</w>":8,"ug</w>":9,"mug</w>":10},"merges":["r e","re d</w>","u g</w>","m ug</w>"]}}')
