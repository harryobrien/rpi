#include <DHT.h>
#include <Adafruit_BMP280.h>
#include <SoftwareSerial.h>

#define DHT_PIN 2
#define RAIN_DPIN 3
#define BT_TX_PIN 10
#define BT_RX_PIN 11
#define MQ2_PIN A0
#define RAIN_APIN A1

#define DHT_TYPE DHT11
#define SERIAL_BAUD 9600
#define BT_BAUD 9600
#define READ_INTERVAL 2000
#define ADC_MAX 1023.0
#define VOLTAGE_REF 5.0

#define GAS_CLEAN 200
#define GAS_LOW 400
#define GAS_MODERATE 600

// Lower value = more rain
#define RAIN_DRY 800
#define RAIN_LIGHT 600
#define RAIN_MODERATE 400
#define RAIN_HEAVY 200

// hPa
#define PRESSURE_MIN 1000
#define PRESSURE_MAX 1025

DHT dht(DHT_PIN, DHT_TYPE);
Adafruit_BMP280 bmp;
SoftwareSerial BTSerial(BT_RX_PIN, BT_TX_PIN);

unsigned long lastReadTime = 0;

struct SensorData {
  float temperature;
  float temperatureF;
  float humidity;
  float pressure;
  int gasRaw;
  float gasVoltage;
  int rainRaw;
  float rainVoltage;
  bool isRaining;
  bool isValid;
};

float adcToVoltage(int adcValue) {
  return adcValue * (VOLTAGE_REF / ADC_MAX);
}

const char* getGasLevel(int gasRaw) {
  if (gasRaw < GAS_CLEAN) return "Clean Air";
  if (gasRaw < GAS_LOW) return "Low";
  if (gasRaw < GAS_MODERATE) return "Moderate";
  return "High - Check for gas leak!";
}

const char* getRainIntensity(int rainRaw) {
  if (rainRaw > RAIN_DRY) return "Dry";
  if (rainRaw > RAIN_LIGHT) return "Light Rain";
  if (rainRaw > RAIN_MODERATE) return "Moderate Rain";
  if (rainRaw > RAIN_HEAVY) return "Heavy Rain";
  return "Very Heavy Rain";
}

SensorData readSensors() {
  SensorData data;
  
  data.humidity = dht.readHumidity();
  data.temperature = dht.readTemperature();
  data.temperatureF = dht.readTemperature(true);
  data.isValid = !isnan(data.humidity) && !isnan(data.temperature);
  
  data.pressure = bmp.readPressure() / 100.0;
  
  data.gasRaw = analogRead(MQ2_PIN);
  data.gasVoltage = adcToVoltage(data.gasRaw);
  
  data.rainRaw = analogRead(RAIN_APIN);
  data.rainVoltage = adcToVoltage(data.rainRaw);
  data.isRaining = digitalRead(RAIN_DPIN) == LOW;
  
  return data;
}

void printSensorData(const SensorData& data) {
  Serial.println(F("=== Sensor Readings ==="));
  
  if (!data.isValid) {
    Serial.println(F("DHT11: Error reading sensor!"));
  } else {
    Serial.print(F("Temperature: "));
    Serial.print(data.temperature);
    Serial.print(F(" C / "));
    Serial.print(data.temperatureF);
    Serial.println(F(" F"));
    
    Serial.print(F("Humidity: "));
    Serial.print(data.humidity);
    Serial.println(F(" %"));
  }
  
  Serial.print(F("MQ2 Raw: "));
  Serial.print(data.gasRaw);
  Serial.print(F(" | Voltage: "));
  Serial.print(data.gasVoltage, 2);
  Serial.println(F(" V"));
  Serial.print(F("Gas Level: "));
  Serial.println(getGasLevel(data.gasRaw));
  
  Serial.print(F("Rain Raw: "));
  Serial.print(data.rainRaw);
  Serial.print(F(" | Voltage: "));
  Serial.print(data.rainVoltage, 2);
  Serial.println(F(" V"));
  Serial.print(F("Rain Detected: "));
  Serial.println(data.isRaining ? F("YES") : F("NO"));
  Serial.print(F("Rain Intensity: "));
  Serial.println(getRainIntensity(data.rainRaw));
  
  Serial.print(F("Pressure: "));
  Serial.print(data.pressure);
  Serial.print(F(" hPa"));
  Serial.println();
  
  Serial.println(F("--------------------------------------------"));
}

void sendSensorDataBT(const SensorData& data) {
  // CSV format: temp,humidity,pressure,gas,rain,raining
  BTSerial.print(data.temperature, 1);
  BTSerial.print(F(","));
  BTSerial.print(data.humidity, 1);
  BTSerial.print(F(","));
  BTSerial.print(data.pressure, 2);
  BTSerial.print(F(","));
  BTSerial.print(data.gasRaw);
  BTSerial.print(F(","));
  BTSerial.print(data.rainRaw);
  BTSerial.print(F(","));
  BTSerial.println(data.isRaining ? 1 : 0);
}

void handleBluetoothInput() {
  while (BTSerial.available()) {
    char cmd = BTSerial.read();
    Serial.print(F("BT received: "));
    Serial.println(cmd);
    
    if (cmd == 'R' || cmd == 'r') {
      lastReadTime = 0;
    }
  }
}

void forwardSerialToBT() {
  while (Serial.available()) {
    BTSerial.print((char)Serial.read());
  }
}

bool initBMP280() {
  if (bmp.begin(0x3B) || bmp.begin(0x3C)) {
    bmp.setSampling(
      Adafruit_BMP280::MODE_NORMAL,
      Adafruit_BMP280::SAMPLING_X2,
      Adafruit_BMP280::SAMPLING_X16,
      Adafruit_BMP280::FILTER_X16,
      Adafruit_BMP280::STANDBY_MS_500
    );
    return true;
  }
  return false;
}

void setup() {
  Serial.begin(SERIAL_BAUD);
  BTSerial.begin(BT_BAUD);
  dht.begin();
  
  pinMode(RAIN_DPIN, INPUT);
  
  Serial.println(F("Initializing sensors..."));
  
  delay(1000);
  BTSerial.print(F("AT"));
  delay(100);
  
  if (initBMP280()) {
    Serial.println(F("BMP280: OK"));
  } else {
    Serial.println(F("BMP280: Not found..."));
    while(1) {}
  }
  
  Serial.println(F("Bluetooth: Ready"));
  Serial.println(F("--------------------------------------------"));
  
  delay(1000);
}

void loop() {
  handleBluetoothInput();
  forwardSerialToBT();
  
  if (millis() - lastReadTime >= READ_INTERVAL) {
    lastReadTime = millis();
    
    SensorData data = readSensors();
    printSensorData(data);
    
    if (data.isValid) {
      sendSensorDataBT(data);
    }
  }
}
