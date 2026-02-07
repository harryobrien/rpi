import os
from sklearn.model_selection import train_test_split

import numpy as np
import pandas as pd
import tensorflow as tf


def wmo_code_to_outlook(code: int) -> int:
    if code in (0, 1):  # Clear sky, mainly clear
        return 0  # sunny
    elif code in (2, 3, 45, 48):  # Partly cloudy, overcast, fog
        return 1  # cloudy
    elif code in (51, 53, 55, 56, 57, 61, 63, 66, 71, 73, 77, 80, 81, 85):
        # Drizzle, light/moderate rain, light snow, light showers
        return 2  # rain_likely
    elif code in (65, 67, 75, 82, 86, 95, 96, 99):
        # Heavy rain, heavy snow, violent showers, thunderstorms
        return 3  # storm_likely
    else:
        return 1  # default to cloudy for unknown codes


def load_open_meteo_data(csv_path: str, forecast_hours: int = 3) -> tuple[np.ndarray, np.ndarray]:
    df = pd.read_csv(csv_path, skiprows=3)

    df.columns = ['time', 'temp', 'humidity', 'weather_code', 'rain', 'pressure']
    df['time'] = pd.to_datetime(df['time'])

    df = df.sort_values('time').reset_index(drop=True)

    df['temp_delta_1h'] = df['temp'] - df['temp'].shift(1)
    df['humidity_delta_1h'] = df['humidity'] - df['humidity'].shift(1)
    df['pressure_delta_1h'] = df['pressure'] - df['pressure'].shift(1)

    df['temp_delta_2h'] = df['temp'] - df['temp'].shift(2)
    df['humidity_delta_2h'] = df['humidity'] - df['humidity'].shift(2)
    df['pressure_delta_2h'] = df['pressure'] - df['pressure'].shift(2)

    df['future_rain_max'] = df['rain'].rolling(window=forecast_hours, min_periods=1).max().shift(-forecast_hours)
    df['future_rain_sum'] = df['rain'].rolling(window=forecast_hours, min_periods=1).sum().shift(-forecast_hours)

    df['future_weather_code'] = df['weather_code'].rolling(window=forecast_hours, min_periods=1).max().shift(-forecast_hours)

    df = df.dropna().reset_index(drop=True)

    feature_cols = [
        'temp', 'humidity', 'pressure',
        'temp_delta_1h', 'humidity_delta_1h', 'pressure_delta_1h',
        'temp_delta_2h', 'humidity_delta_2h', 'pressure_delta_2h',
    ]
    X = df[feature_cols].values.astype(np.float32)

    rain_prob = np.clip(df['future_rain_sum'].values / 10.0, 0.0, 1.0).reshape(-1, 1)

    outlooks = df['future_weather_code'].apply(lambda x: wmo_code_to_outlook(int(x))).values
    outlook_onehot = np.eye(4, dtype=np.float32)[outlooks]

    y = np.concatenate([rain_prob, outlook_onehot], axis=1).astype(np.float32)

    print(f"Loaded {len(X)} samples from {csv_path}")
    print(f"Feature shape: {X.shape}, Label shape: {y.shape}")
    print(f"Outlook distribution: sunny={np.sum(outlooks==0)}, cloudy={np.sum(outlooks==1)}, "
          f"rain_likely={np.sum(outlooks==2)}, storm_likely={np.sum(outlooks==3)}")

    return X, y


def normalize_features(X: np.ndarray) -> tuple[np.ndarray, np.ndarray, np.ndarray]:
    mean = X.mean(axis=0)
    std = X.std(axis=0)
    std[std == 0] = 1.0
    X_norm = (X - mean) / std
    return X_norm, mean, std


def create_model() -> tf.keras.Model:
    inputs = tf.keras.layers.Input(shape=(9,), name="sensor_features")

    x = tf.keras.layers.Dense(64, activation="relu")(inputs)
    x = tf.keras.layers.BatchNormalization()(x)
    x = tf.keras.layers.Dropout(0.3)(x)
    x = tf.keras.layers.Dense(32, activation="relu")(x)
    x = tf.keras.layers.BatchNormalization()(x)
    x = tf.keras.layers.Dropout(0.2)(x)

    rain_branch = tf.keras.layers.Dense(16, activation="relu")(x)
    rain_output = tf.keras.layers.Dense(1, activation="sigmoid", name="rain_prob")(rain_branch)

    outlook_branch = tf.keras.layers.Dense(16, activation="relu")(x)
    outlook_output = tf.keras.layers.Dense(4, activation="softmax", name="outlook")(outlook_branch)

    output = tf.keras.layers.Concatenate(name="output")([rain_output, outlook_output])

    model = tf.keras.Model(inputs=inputs, outputs=output)
    return model


def compute_class_weights(y: np.ndarray, max_weight: float = 5.0, use_sqrt: bool = True) -> np.ndarray:
    outlook_classes = np.argmax(y[:, 1:], axis=1)
    class_counts = np.bincount(outlook_classes, minlength=4)
    total = len(outlook_classes)

    weights = np.ones(4, dtype=np.float32)
    for i in range(4):
        if class_counts[i] > 0:
            weights[i] = total / (4 * class_counts[i])

    print(f"Raw class weights: sunny={weights[0]:.2f}, cloudy={weights[1]:.2f}, "
          f"rain_likely={weights[2]:.2f}, storm_likely={weights[3]:.2f}")

    if use_sqrt:
        weights = np.sqrt(weights)

    weights = np.clip(weights, 0.5, max_weight)

    weights = weights / weights.mean()

    print(f"Adjusted weights: sunny={weights[0]:.2f}, cloudy={weights[1]:.2f}, "
          f"rain_likely={weights[2]:.2f}, storm_likely={weights[3]:.2f}")

    return weights


def make_weighted_loss(class_weights: np.ndarray):
    weights_tensor = tf.constant(class_weights, dtype=tf.float32)

    def weighted_combined_loss(y_true: tf.Tensor, y_pred: tf.Tensor) -> tf.Tensor:
        rain_true = y_true[:, 0:1]
        rain_pred = y_pred[:, 0:1]
        rain_loss = tf.reduce_mean(tf.square(rain_true - rain_pred), axis=-1)

        outlook_true = y_true[:, 1:5]
        outlook_pred = y_pred[:, 1:5]

        outlook_pred = tf.clip_by_value(outlook_pred, 1e-7, 1.0 - 1e-7)

        per_class_loss = -outlook_true * tf.math.log(outlook_pred)

        weighted_loss = per_class_loss * weights_tensor

        outlook_loss = tf.reduce_sum(weighted_loss, axis=-1)

        return rain_loss + 2.0 * outlook_loss

    return weighted_combined_loss


def outlook_accuracy(y_true: tf.Tensor, y_pred: tf.Tensor) -> tf.Tensor:
    outlook_true = tf.argmax(y_true[:, 1:5], axis=1)
    outlook_pred = tf.argmax(y_pred[:, 1:5], axis=1)
    return tf.cast(tf.equal(outlook_true, outlook_pred), tf.float32)


def rain_mae(y_true: tf.Tensor, y_pred: tf.Tensor) -> tf.Tensor:
    return tf.reduce_mean(tf.abs(y_true[:, 0] - y_pred[:, 0]))


def train_model(
    X_train: np.ndarray,
    y_train: np.ndarray,
    X_val: np.ndarray,
    y_val: np.ndarray,
    class_weights: np.ndarray,
    epochs: int = 150,
    batch_size: int = 32,
) -> tf.keras.Model:
    model = create_model()

    model.compile(
        optimizer=tf.keras.optimizers.Adam(learning_rate=0.001),
        loss=make_weighted_loss(class_weights),
        metrics=[rain_mae, outlook_accuracy],
    )

    callbacks = [
        tf.keras.callbacks.EarlyStopping(
            monitor="val_loss",
            patience=15,
            restore_best_weights=True,
        ),
        tf.keras.callbacks.ReduceLROnPlateau(
            monitor="val_loss",
            factor=0.5,
            patience=7,
            min_lr=1e-6,
        ),
    ]

    model.fit(
        X_train,
        y_train,
        epochs=epochs,
        batch_size=batch_size,
        validation_data=(X_val, y_val),
        callbacks=callbacks,
        verbose=1,
    )

    return model


def convert_to_tflite(model: tf.keras.Model, output_path: str):
    converter = tf.lite.TFLiteConverter.from_keras_model(model)
    converter.optimizations = [tf.lite.Optimize.DEFAULT]
    tflite_model = converter.convert()

    with open(output_path, "wb") as f:
        f.write(tflite_model)

    print(f"Model saved to {output_path}")


def save_normalization_params(mean: np.ndarray, std: np.ndarray, output_dir: str):
    np.save(os.path.join(output_dir, "normalization_mean.npy"), mean)
    np.save(os.path.join(output_dir, "normalization_std.npy"), std)
    print(f"Normalization parameters saved to {output_dir}")

    print("\nNormalization constants for Rust:")
    print(f"const FEATURE_MEAN: [f32; 9] = {mean.tolist()};")
    print(f"const FEATURE_STD: [f32; 9] = {std.tolist()};")


def evaluate_model(model: tf.keras.Model, X_test: np.ndarray, y_test: np.ndarray):
    print("\n" + "=" * 50)
    print("Model Evaluation on Test Set")
    print("=" * 50)

    y_pred = model.predict(X_test, verbose=0)

    rain_true = y_test[:, 0]
    rain_pred = y_pred[:, 0]
    rain_mae = np.mean(np.abs(rain_true - rain_pred))
    rain_rmse = np.sqrt(np.mean((rain_true - rain_pred) ** 2))
    print("\nRain Probability:")
    print(f"  MAE:  {rain_mae:.4f}")
    print(f"  RMSE: {rain_rmse:.4f}")

    outlook_true = np.argmax(y_test[:, 1:5], axis=1)
    outlook_pred = np.argmax(y_pred[:, 1:5], axis=1)
    accuracy = np.mean(outlook_true == outlook_pred)
    print("\nOutlook Classification:")
    print(f"  Accuracy: {accuracy:.4f} ({accuracy * 100:.1f}%)")

    class_names = ["sunny", "cloudy", "rain_likely", "storm_likely"]
    print("\n  Per-class accuracy:")
    for i, name in enumerate(class_names):
        mask = outlook_true == i
        if np.sum(mask) > 0:
            class_acc = np.mean(outlook_pred[mask] == i)
            print(f"    {name:12}: {class_acc:.4f} ({np.sum(mask)} samples)")
        else:
            print(f"    {name:12}: N/A (0 samples)")

    print("\n  Confusion matrix (rows=true, cols=predicted):")
    for i, true_name in enumerate(class_names):
        row = []
        for j in range(4):
            count = np.sum((outlook_true == i) & (outlook_pred == j))
            row.append(f"{count:4d}")
        print(f"    {true_name:12}: [{', '.join(row)}]")

    print("=" * 50)


def main():
    script_dir = os.path.dirname(os.path.abspath(__file__))
    csv_path = os.path.join(script_dir, "open-meteo-data.csv")

    print("Loading Open-Meteo weather data...")
    X, y = load_open_meteo_data(csv_path, forecast_hours=3)

    X_train, X_temp, y_train, y_temp = train_test_split(
        X, y, test_size=0.3, random_state=42, shuffle=True
    )
    X_val, X_test, y_val, y_test = train_test_split(
        X_temp, y_temp, test_size=0.5, random_state=42
    )

    print("\nDataset splits:")
    print(f"Train: {len(X_train)} samples")
    print(f"Val: {len(X_val)} samples")
    print(f"Test: {len(X_test)} samples")

    print("\nNormalizing features...")
    X_train_norm, mean, std = normalize_features(X_train)
    X_val_norm = (X_val - mean) / std
    X_test_norm = (X_test - mean) / std

    print("\nComputing class weights...")
    class_weights = compute_class_weights(y_train)

    print("\nTraining model...")
    model = train_model(X_train_norm, y_train, X_val_norm, y_val, class_weights)

    evaluate_model(model, X_test_norm, y_test)

    print("\nConverting to TFLite...")
    output_dir = os.path.join(script_dir, "..", "models")
    os.makedirs(output_dir, exist_ok=True)

    model_path = os.path.join(output_dir, "weather_model.tflite")
    convert_to_tflite(model, model_path)

    save_normalization_params(mean, std, output_dir)


if __name__ == "__main__":
    main()
